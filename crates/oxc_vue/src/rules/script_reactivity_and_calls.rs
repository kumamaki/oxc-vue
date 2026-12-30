//! Reactivity and call-restriction Vue rules:
//! - `script/no-ref-as-operand`
//! - `vue/no-ref-object-reactivity-loss`
//! - `vue/no-restricted-call-after-await`
//! - `vue/no-restricted-custom-event`
//! - `vue/no-setup-props-reactivity-loss`

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionBody, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator,
    AssignmentTarget, AwaitExpression, BinaryExpression, BindingPattern, CallExpression,
    ConditionalExpression, Expression, Function, IfStatement, ImportDeclarationSpecifier,
    LogicalExpression, ObjectExpression, ObjectPattern, ObjectPropertyKind, Program, PropertyKey,
    Statement, StaticMemberExpression, SwitchStatement, TSType, TemplateLiteral, UnaryExpression,
    UpdateExpression, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span as HtmlSpan,
    ast::{AttributeKind, Interpolation, NodeId, NodeKind, Root},
};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType, Span};
use phf::{Set, phf_set};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    expr::{parse_expression, unwrap_parens},
    regex_match::PatternMatcher,
    rules::script_component_rules::collect_vue_objects,
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
};

pub const RULE_NO_REF_AS_OPERAND: &str = "script/no-ref-as-operand";
pub const RULE_NO_REF_OBJECT_REACTIVITY_LOSS: &str = "vue/no-ref-object-reactivity-loss";
pub const RULE_NO_RESTRICTED_CALL_AFTER_AWAIT: &str = "vue/no-restricted-call-after-await";
pub const RULE_NO_RESTRICTED_CUSTOM_EVENT: &str = "vue/no-restricted-custom-event";
pub const RULE_NO_SETUP_PROPS_REACTIVITY_LOSS: &str = "vue/no-setup-props-reactivity-loss";

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RestrictedCallAfterAwaitEntry {
    pub module: String,
    pub path: Vec<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NoRestrictedCallAfterAwaitOptions {
    pub entries: Vec<RestrictedCallAfterAwaitEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PathOption {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedCallEntry {
    module: String,
    path: Option<PathOption>,
    message: Option<String>,
}

impl NoRestrictedCallAfterAwaitOptions {
    /// Parse ESLint positional options for `vue/no-restricted-call-after-await`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            let parsed: RawRestrictedCallEntry =
                serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
            if let Some(msg) = &parsed.message
                && msg.is_empty()
            {
                return Err("`message` must not be empty.".to_string());
            }
            let path = match parsed.path {
                Some(PathOption::One(p)) => vec![p],
                Some(PathOption::Many(ps)) => ps,
                None => vec!["default".to_string()],
            };
            entries.push(RestrictedCallAfterAwaitEntry {
                module: parsed.module,
                path,
                message: parsed.message,
            });
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone)]
pub struct RestrictedCustomEventEntry {
    pub matcher: PatternMatcher,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NoRestrictedCustomEventOptions {
    pub entries: Vec<RestrictedCustomEventEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedEventObject {
    event: String,
    message: Option<String>,
    #[serde(default)]
    suggest: Option<String>,
}

impl NoRestrictedCustomEventOptions {
    /// Parse ESLint positional options for `vue/no-restricted-custom-event`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if let Some(s) = item.as_str() {
                let matcher = PatternMatcher::compile(&[s.to_string()])?;
                entries.push(RestrictedCustomEventEntry { matcher, message: None });
            } else {
                let parsed: RawRestrictedEventObject =
                    serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
                if let Some(msg) = &parsed.message
                    && msg.is_empty()
                {
                    return Err("`message` must not be empty.".to_string());
                }
                let _ = parsed.suggest;
                let matcher = PatternMatcher::compile(&[parsed.event])?;
                entries.push(RestrictedCustomEventEntry { matcher, message: parsed.message });
            }
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Default)]
pub struct ScriptReactivityConfig {
    pub ref_as_operand: bool,
    pub ref_object_reactivity_loss: bool,
    pub restricted_call_after_await: Option<NoRestrictedCallAfterAwaitOptions>,
    pub restricted_custom_event: Option<NoRestrictedCustomEventOptions>,
    pub setup_props_reactivity_loss: bool,
}

impl ScriptReactivityConfig {
    pub const fn any_enabled(&self) -> bool {
        self.ref_as_operand
            || self.ref_object_reactivity_loss
            || self.restricted_call_after_await.is_some()
            || self.restricted_custom_event.is_some()
            || self.setup_props_reactivity_loss
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    filename: &str,
    config: &ScriptReactivityConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }

    if let Some(opts) = &config.restricted_custom_event
        && !opts.entries.is_empty()
        && let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        check_template_restricted_events(root, tmpl_id, doc.source, opts, out);
    }

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        run_program_checks(
            &parsed.program,
            script.content,
            filename,
            script.content_span.start,
            true,
            script.setup,
            config,
            out,
        );
    }
}

pub fn check_module(
    source: &str,
    filename: &str,
    config: &ScriptReactivityConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::jsx());
    let parsed = Source::from_str(source, source_type, &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    run_program_checks(&parsed.program, source, filename, 0, false, false, config, out);
}

#[expect(clippy::too_many_arguments)]
fn run_program_checks(
    program: &Program<'_>,
    _script_src: &str,
    filename: &str,
    base: u32,
    is_sfc: bool,
    is_script_setup: bool,
    config: &ScriptReactivityConfig,
    out: &mut Vec<Finding>,
) {
    if config.ref_as_operand {
        check_no_ref_as_operand(program, base, is_script_setup, out);
    }
    if config.ref_object_reactivity_loss {
        check_no_ref_object_reactivity_loss(program, base, is_script_setup, out);
    }
    if let Some(opts) = &config.restricted_call_after_await
        && !opts.entries.is_empty()
    {
        check_no_restricted_call_after_await(program, filename, base, opts, out);
    }
    if let Some(opts) = &config.restricted_custom_event
        && !opts.entries.is_empty()
    {
        check_script_restricted_events(program, base, opts, out);
    }
    if config.setup_props_reactivity_loss {
        check_no_setup_props_reactivity_loss(program, filename, base, is_sfc, is_script_setup, out);
    }
}

// ---------------------------------------------------------------------------
// Shared Ref-object extraction
// ---------------------------------------------------------------------------

static VUE_REF_CREATORS: Set<&'static str> = phf_set! {
    "ref", "computed", "toRef", "customRef", "shallowRef", "useTemplateRef", "toRefs",
};

static VUE_REF_TYPE_NAMES: Set<&'static str> = phf_set! {
    "Ref", "ComputedRef", "WritableComputedRef", "ShallowRef", "TemplateRef",
};

fn is_vue_package(source: &str) -> bool {
    matches!(
        source,
        "vue" | "@vue/reactivity" | "@vue/runtime-core" | "@vue/composition-api" | "nuxt/app" | "#imports"
    )
}

#[derive(Clone)]
struct RefVarInfo {
    /// Creator function name (e.g. `"ref"`, `"computed"`, `"defineModel"`), or `None` for type-only `Ref<T>`.
    method: Option<String>,
    is_const: bool,
    /// Whether this ref came from `ref()`/`toRefs()`/etc. rather than type-only `Ref<T>`.
    is_ref_init: bool,
}

fn collect_vue_ref_imports(program: &Program<'_>) -> (FxHashMap<String, String>, FxHashSet<String>) {
    let mut local_to_creator: FxHashMap<String, String> = FxHashMap::default();
    let mut vue_namespaces: FxHashSet<String> = FxHashSet::default();
    for stmt in &program.body {
        let Statement::ImportDeclaration(imp) = stmt else {
            continue;
        };
        if imp.import_kind.is_type() {
            continue;
        }
        let Some(src) = imp.source.value.as_str() else {
            continue;
        };
        if !is_vue_package(src) {
            continue;
        }
        if let Some(specs) = &imp.specifiers {
            for spec in specs {
                match spec {
                    ImportDeclarationSpecifier::ImportSpecifier(s) if !s.import_kind.is_type() => {
                        let imported = s.imported.name();
                        if VUE_REF_CREATORS.contains(imported.as_str()) {
                            local_to_creator
                                .insert(s.local.name.as_str().to_string(), imported.to_string());
                        }
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                        vue_namespaces.insert(ns.local.name.as_str().to_string());
                    }
                    _ => {}
                }
            }
        }
    }
    (local_to_creator, vue_namespaces)
}

fn match_ref_creator_call(
    expr: &Expression<'_>,
    local_to_creator: &FxHashMap<String, String>,
    vue_namespaces: &FxHashSet<String>,
    _is_script_setup: bool,
) -> Option<String> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return None;
    };
    match unwrap_parens(&call.callee) {
        Expression::Identifier(id) => {
            let name = id.name.as_str();
            if name == "defineModel" {
                return Some("defineModel".to_string());
            }
            local_to_creator.get(name).cloned()
        }
        Expression::StaticMemberExpression(m) => {
            if let Expression::Identifier(obj) = unwrap_parens(&m.object)
                && vue_namespaces.contains(obj.name.as_str())
                && VUE_REF_CREATORS.contains(m.property.name.as_str())
            {
                return Some(m.property.name.as_str().to_string());
            }
            None
        }
        _ => None,
    }
}

fn is_ref_ts_type(ty: &TSType<'_>) -> bool {
    match ty {
        TSType::TSTypeReference(r) => {
            if let oxc_ast::ast::TSTypeName::IdentifierReference(id) = &r.type_name {
                return VUE_REF_TYPE_NAMES.contains(id.name.as_str());
            }
            false
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 1. `script/no-ref-as-operand`
// ---------------------------------------------------------------------------

fn check_no_ref_as_operand(
    program: &Program<'_>,
    base: u32,
    is_script_setup: bool,
    out: &mut Vec<Finding>,
) {
    struct ScopedChecker<'a> {
        base: u32,
        local_to_creator: &'a FxHashMap<String, String>,
        vue_namespaces: &'a FxHashSet<String>,
        is_script_setup: bool,
        scopes: Vec<FxHashMap<String, Option<RefVarInfo>>>,
        emit_vars: FxHashSet<String>,
        ctx_vars: FxHashSet<String>,
        cur_decl_is_const: bool,
        in_tagged_template: bool,
        in_logical_operand_context: bool,
        reported: FxHashSet<Span>,
        out: &'a mut Vec<Finding>,
    }

    impl ScopedChecker<'_> {
        fn define(&mut self, name: String, info: Option<RefVarInfo>) {
            if let Some(top) = self.scopes.last_mut() {
                top.insert(name, info);
            }
        }

        fn update_existing(&mut self, name: &str, info: RefVarInfo) {
            for scope in self.scopes.iter_mut().rev() {
                if scope.contains_key(name) {
                    scope.insert(name.to_string(), Some(info));
                    return;
                }
            }
        }

        fn lookup(&self, name: &str) -> Option<&RefVarInfo> {
            for scope in self.scopes.iter().rev() {
                if let Some(entry) = scope.get(name) {
                    return entry.as_ref();
                }
            }
            None
        }

        fn bind_non_ref_pattern(&mut self, pat: &BindingPattern<'_>) {
            match pat {
                BindingPattern::BindingIdentifier(id) => {
                    self.define(id.name.as_str().to_string(), None);
                }
                BindingPattern::AssignmentPattern(a) => self.bind_non_ref_pattern(&a.left),
                BindingPattern::ObjectPattern(op) => {
                    for p in &op.properties {
                        self.bind_non_ref_pattern(&p.value);
                    }
                    if let Some(r) = &op.rest {
                        self.bind_non_ref_pattern(&r.argument);
                    }
                }
                BindingPattern::ArrayPattern(ap) => {
                    for el in &ap.elements {
                        if let Some(bp) = array_elem_binding_pattern(el) {
                            self.bind_non_ref_pattern(bp);
                        }
                    }
                    if let Some(r) = &ap.rest {
                        self.bind_non_ref_pattern(&r.argument);
                    }
                }
            }
        }

        fn report_ident_if_ref(
            &mut self,
            name: &str,
            span: Span,
            check_type: bool,
            const_only: bool,
        ) {
            let Some(info) = self.lookup(name).cloned() else {
                return;
            };
            if const_only && !info.is_const {
                return;
            }
            if !info.is_ref_init && !check_type {
                return;
            }
            if !self.reported.insert(span) {
                return;
            }
            let message = if let Some(method) = &info.method {
                format!("Must use `.value` to read or write the value wrapped by `{method}()`.")
            } else {
                "Must use `.value` to read or write the value of a ref.".to_string()
            };
            let end = self.base + span.end;
            self.out.push(Finding {
                rule: RULE_NO_REF_AS_OPERAND,
                message,
                start: self.base + span.start,
                end,
                edits: vec![Edit { start: end, end, text: ".value".to_string() }],
            });
        }

        fn check_expr_ident(&mut self, expr: &Expression<'_>, check_type: bool, const_only: bool) {
            if let Expression::Identifier(id) = unwrap_parens(expr) {
                self.report_ident_if_ref(id.name.as_str(), id.span, check_type, const_only);
            }
        }
    }

    impl<'a> Visit<'a> for ScopedChecker<'_> {
        fn visit_block_statement(&mut self, block: &oxc_ast::ast::BlockStatement<'a>) {
            self.scopes.push(FxHashMap::default());
            walk::walk_block_statement(self, block);
            self.scopes.pop();
        }

        fn visit_function(&mut self, f: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {
            self.scopes.push(FxHashMap::default());
            for param in &f.params.items {
                if let BindingPattern::BindingIdentifier(id) = &param.pattern
                    && let Some(ta) = &param.type_annotation
                    && is_ref_ts_type(&ta.type_annotation)
                {
                    self.define(
                        id.name.as_str().to_string(),
                        Some(RefVarInfo { method: None, is_const: false, is_ref_init: false }),
                    );
                } else {
                    self.bind_non_ref_pattern(&param.pattern);
                }
            }
            if let Some(rest) = &f.params.rest {
                self.bind_non_ref_pattern(&rest.rest.argument);
            }
            if let Some(body) = &f.body {
                for stmt in &body.statements {
                    self.visit_statement(stmt);
                }
            }
            self.scopes.pop();
        }

        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.scopes.push(FxHashMap::default());
            for param in &f.params.items {
                if let BindingPattern::BindingIdentifier(id) = &param.pattern
                    && let Some(ta) = &param.type_annotation
                    && is_ref_ts_type(&ta.type_annotation)
                {
                    self.define(
                        id.name.as_str().to_string(),
                        Some(RefVarInfo { method: None, is_const: false, is_ref_init: false }),
                    );
                } else {
                    self.bind_non_ref_pattern(&param.pattern);
                }
            }
            if let Some(rest) = &f.params.rest {
                self.bind_non_ref_pattern(&rest.rest.argument);
            }
            match &f.body {
                ArrowFunctionBody::FunctionBody(body) => {
                    for stmt in &body.statements {
                        self.visit_statement(stmt);
                    }
                }
                _ => {
                    if let Some(e) = f.get_expression() {
                        self.visit_expression(e);
                    }
                }
            }
            self.scopes.pop();
        }

        fn visit_variable_declaration(&mut self, decl: &oxc_ast::ast::VariableDeclaration<'a>) {
            let prev = self.cur_decl_is_const;
            self.cur_decl_is_const = decl.kind == VariableDeclarationKind::Const;
            walk::walk_variable_declaration(self, decl);
            self.cur_decl_is_const = prev;
        }

        fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
            let mut bound_as_ref = false;
            if let Some(init) = &d.init {
                if let Some(method) = match_ref_creator_call(
                    init,
                    self.local_to_creator,
                    self.vue_namespaces,
                    self.is_script_setup,
                ) {
                    if method == "toRefs" {
                        if let BindingPattern::ObjectPattern(op) = &d.id {
                            for prop in &op.properties {
                                if let BindingPattern::BindingIdentifier(id) = &prop.value {
                                    self.define(
                                        id.name.as_str().to_string(),
                                        Some(RefVarInfo {
                                            method: Some(method.clone()),
                                            is_const: self.cur_decl_is_const,
                                            is_ref_init: true,
                                        }),
                                    );
                                }
                            }
                            bound_as_ref = true;
                        }
                    } else if method == "defineModel" {
                        let target_name = match &d.id {
                            BindingPattern::ArrayPattern(ap) => ap.elements.first().and_then(|e| {
                                if let oxc_ast::ast::ArrayPatternElement::BindingIdentifier(id) = e
                                {
                                    Some(id.name.as_str())
                                } else {
                                    None
                                }
                            }),
                            BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                            _ => None,
                        };
                        if let Some(name) = target_name {
                            self.define(
                                name.to_string(),
                                Some(RefVarInfo {
                                    method: Some(method),
                                    is_const: self.cur_decl_is_const,
                                    is_ref_init: true,
                                }),
                            );
                            bound_as_ref = true;
                        }
                    } else if let BindingPattern::BindingIdentifier(id) = &d.id {
                        self.define(
                            id.name.as_str().to_string(),
                            Some(RefVarInfo {
                                method: Some(method),
                                is_const: self.cur_decl_is_const,
                                is_ref_init: true,
                            }),
                        );
                        bound_as_ref = true;
                    }
                } else if let Expression::Identifier(src_id) = unwrap_parens(init)
                    && let Some(existing) = self.lookup(src_id.name.as_str()).cloned()
                    && let BindingPattern::BindingIdentifier(id) = &d.id
                {
                    self.define(
                        id.name.as_str().to_string(),
                        Some(RefVarInfo { is_const: self.cur_decl_is_const, ..existing }),
                    );
                    bound_as_ref = true;
                } else if self.is_script_setup
                    && let Expression::CallExpression(call) = unwrap_parens(init)
                    && let Expression::Identifier(callee) = unwrap_parens(&call.callee)
                    && callee.name == "defineEmits"
                    && let BindingPattern::BindingIdentifier(id) = &d.id
                {
                    self.emit_vars.insert(id.name.as_str().to_string());
                }
            }
            if !bound_as_ref {
                if let BindingPattern::BindingIdentifier(id) = &d.id
                    && let Some(ta) = &d.type_annotation
                    && is_ref_ts_type(&ta.type_annotation)
                {
                    self.define(
                        id.name.as_str().to_string(),
                        Some(RefVarInfo {
                            method: None,
                            is_const: self.cur_decl_is_const,
                            is_ref_init: false,
                        }),
                    );
                } else {
                    self.bind_non_ref_pattern(&d.id);
                }
            }
            walk::walk_variable_declarator(self, d);
        }

        fn visit_object_expression(&mut self, obj: &ObjectExpression<'a>) {
            for prop in &obj.properties {
                let setup_params = match prop {
                    ObjectPropertyKind::MethodProperty(m)
                        if prop_static_name(&m.key) == Some("setup") =>
                    {
                        Some(&m.value.params)
                    }
                    ObjectPropertyKind::ObjectProperty(p)
                        if prop_static_name(&p.key) == Some("setup") =>
                    {
                        match unwrap_parens(&p.value) {
                            Expression::FunctionExpression(f) => Some(&f.params),
                            Expression::ArrowFunctionExpression(a) => Some(&a.params),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some(params) = setup_params
                    && let Some(second) = params.items.get(1)
                {
                    let pat = match &second.pattern {
                        BindingPattern::AssignmentPattern(a) => &a.left,
                        other => other,
                    };
                    match pat {
                        BindingPattern::BindingIdentifier(id) => {
                            self.ctx_vars.insert(id.name.as_str().to_string());
                        }
                        BindingPattern::ObjectPattern(op) => {
                            for bp in &op.properties {
                                if prop_static_name(&bp.key) == Some("emit")
                                    && let BindingPattern::BindingIdentifier(id) = &bp.value
                                {
                                    self.emit_vars.insert(id.name.as_str().to_string());
                                }
                            }
                        }
                        BindingPattern::ArrayPattern(_) | BindingPattern::AssignmentPattern(_) => {}
                    }
                }
            }
            walk::walk_object_expression(self, obj);
        }

        fn visit_if_statement(&mut self, stmt: &IfStatement<'a>) {
            self.check_expr_ident(&stmt.test, true, false);
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = true;
            self.visit_expression(&stmt.test);
            self.in_logical_operand_context = prev;
            self.visit_statement(&stmt.consequent);
            if let Some(alt) = &stmt.alternate {
                self.visit_statement(alt);
            }
        }

        fn visit_switch_statement(&mut self, stmt: &SwitchStatement<'a>) {
            self.check_expr_ident(&stmt.discriminant, true, false);
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = true;
            self.visit_expression(&stmt.discriminant);
            self.in_logical_operand_context = prev;
            for case in &stmt.cases {
                self.visit_switch_case(case);
            }
        }

        fn visit_unary_expression(&mut self, expr: &UnaryExpression<'a>) {
            self.check_expr_ident(&expr.argument, true, false);
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = true;
            self.visit_expression(&expr.argument);
            self.in_logical_operand_context = prev;
        }

        fn visit_update_expression(&mut self, expr: &UpdateExpression<'a>) {
            if let oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) =
                &expr.argument
            {
                self.report_ident_if_ref(id.name.as_str(), id.span, true, false);
            }
            walk::walk_update_expression(self, expr);
        }

        fn visit_binary_expression(&mut self, expr: &BinaryExpression<'a>) {
            self.check_expr_ident(&expr.left, true, false);
            self.check_expr_ident(&expr.right, true, false);
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = true;
            self.visit_expression(&expr.left);
            self.visit_expression(&expr.right);
            self.in_logical_operand_context = prev;
        }

        fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
            if expr.operator == AssignmentOperator::Assign {
                if let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left {
                    if let Some(method) = match_ref_creator_call(
                        &expr.right,
                        self.local_to_creator,
                        self.vue_namespaces,
                        self.is_script_setup,
                    ) {
                        self.update_existing(
                            id.name.as_str(),
                            RefVarInfo {
                                method: Some(method),
                                is_const: false,
                                is_ref_init: true,
                            },
                        );
                    } else {
                        self.report_ident_if_ref(id.name.as_str(), id.span, false, false);
                    }
                }
            } else {
                if let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left {
                    self.report_ident_if_ref(id.name.as_str(), id.span, true, false);
                }
                self.check_expr_ident(&expr.right, true, false);
            }
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = false;
            walk::walk_assignment_expression(self, expr);
            self.in_logical_operand_context = prev;
        }

        fn visit_logical_expression(&mut self, expr: &LogicalExpression<'a>) {
            self.check_expr_ident(&expr.left, true, true);
            if self.in_logical_operand_context {
                self.check_expr_ident(&expr.right, true, true);
            }
            walk::walk_logical_expression(self, expr);
        }

        fn visit_conditional_expression(&mut self, expr: &ConditionalExpression<'a>) {
            self.check_expr_ident(&expr.test, true, false);
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = true;
            self.visit_expression(&expr.test);
            self.in_logical_operand_context = false;
            self.visit_expression(&expr.consequent);
            self.visit_expression(&expr.alternate);
            self.in_logical_operand_context = prev;
        }

        fn visit_tagged_template_expression(
            &mut self,
            expr: &oxc_ast::ast::TaggedTemplateExpression<'a>,
        ) {
            self.visit_expression(&expr.tag);
            let prev = self.in_tagged_template;
            self.in_tagged_template = true;
            self.visit_template_literal(&expr.quasi);
            self.in_tagged_template = prev;
        }

        fn visit_template_literal(&mut self, tpl: &TemplateLiteral<'a>) {
            if !self.in_tagged_template {
                for sub in &tpl.expressions {
                    self.check_expr_ident(sub, true, false);
                }
            }
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = !self.in_tagged_template;
            walk::walk_template_literal(self, tpl);
            self.in_logical_operand_context = prev;
        }

        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            if !matches!(member.property.name.as_str(), "value" | "effect") {
                self.check_expr_ident(&member.object, true, false);
            }
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = false;
            walk::walk_static_member_expression(self, member);
            self.in_logical_operand_context = prev;
        }

        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            let prop_name = match unwrap_parens(&member.expression) {
                Expression::StringLiteral(s) => s.value.as_str(),
                _ => None,
            };
            if let Some(name) = prop_name
                && !matches!(name, "value" | "effect")
            {
                self.check_expr_ident(&member.object, true, false);
            }
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = false;
            walk::walk_computed_member_expression(self, member);
            self.in_logical_operand_context = prev;
        }

        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let is_emit_call = match unwrap_parens(&call.callee) {
                Expression::Identifier(id) => self.emit_vars.contains(id.name.as_str()),
                Expression::StaticMemberExpression(m) if m.property.name == "emit" => {
                    matches!(
                        unwrap_parens(&m.object),
                        Expression::Identifier(id) if self.ctx_vars.contains(id.name.as_str())
                    )
                }
                _ => false,
            };
            if is_emit_call && call.arguments.first().is_some_and(arg_is_string_lit) {
                for arg in call.arguments.iter().skip(1) {
                    if let Some(Expression::Identifier(id)) = arg.as_expression() {
                        self.report_ident_if_ref(id.name.as_str(), id.span, true, false);
                    }
                }
            }
            let prev = self.in_logical_operand_context;
            self.in_logical_operand_context = false;
            walk::walk_call_expression(self, call);
            self.in_logical_operand_context = prev;
        }
    }

    let (local_to_creator, vue_namespaces) = collect_vue_ref_imports(program);
    let mut checker = ScopedChecker {
        base,
        local_to_creator: &local_to_creator,
        vue_namespaces: &vue_namespaces,
        is_script_setup,
        scopes: vec![FxHashMap::default()],
        emit_vars: FxHashSet::default(),
        ctx_vars: FxHashSet::default(),
        cur_decl_is_const: false,
        in_tagged_template: false,
        in_logical_operand_context: false,
        reported: FxHashSet::default(),
        out,
    };
    checker.visit_program(program);
}

// ---------------------------------------------------------------------------
// 2. `vue/no-ref-object-reactivity-loss`
// ---------------------------------------------------------------------------

fn check_no_ref_object_reactivity_loss(
    program: &Program<'_>,
    base: u32,
    is_script_setup: bool,
    out: &mut Vec<Finding>,
) {
    struct LossVisitor<'a> {
        base: u32,
        local_to_creator: &'a FxHashMap<String, String>,
        vue_namespaces: &'a FxHashSet<String>,
        is_script_setup: bool,
        next_scope_id: usize,
        scope_stack: Vec<usize>,
        /// `(scope_id, var_name)` -> `define_scope_id`
        ref_scopes: Vec<FxHashMap<String, usize>>,
        /// Variables holding the whole object returned by `toRefs(...)` -> `define_scope_id`.
        to_refs_scopes: Vec<FxHashMap<String, usize>>,
        /// Spans of `MemberExpression`s that are on the write side of `=` or `++`/`--`.
        write_member_spans: FxHashSet<Span>,
        /// Spans of synchronous non-async non-generator IIFEs (do not push a new scope).
        iife_fn_spans: FxHashSet<Span>,
        out: &'a mut Vec<Finding>,
    }

    impl LossVisitor<'_> {
        fn current_scope(&self) -> usize {
            *self.scope_stack.last().unwrap_or(&0)
        }

        fn push_scope(&mut self) {
            self.next_scope_id += 1;
            self.scope_stack.push(self.next_scope_id);
            self.ref_scopes.push(FxHashMap::default());
            self.to_refs_scopes.push(FxHashMap::default());
        }

        fn pop_scope(&mut self) {
            self.scope_stack.pop();
            self.ref_scopes.pop();
            self.to_refs_scopes.pop();
        }

        fn define_ref(&mut self, name: String) {
            let cur = self.current_scope();
            if let Some(map) = self.ref_scopes.last_mut() {
                map.insert(name, cur);
            }
        }

        fn define_to_refs(&mut self, name: String) {
            let cur = self.current_scope();
            if let Some(map) = self.to_refs_scopes.last_mut() {
                map.insert(name, cur);
            }
        }

        fn lookup_ref_scope(&self, name: &str) -> Option<usize> {
            for map in self.ref_scopes.iter().rev() {
                if let Some(&sc) = map.get(name) {
                    return Some(sc);
                }
            }
            None
        }

        fn lookup_to_refs_scope(&self, name: &str) -> Option<usize> {
            for map in self.to_refs_scopes.iter().rev() {
                if let Some(&sc) = map.get(name) {
                    return Some(sc);
                }
            }
            None
        }

        fn check_value_read(&mut self, obj_expr: &Expression<'_>, report_span: Span) {
            let cur = self.current_scope();
            match unwrap_parens(obj_expr) {
                Expression::Identifier(id) => {
                    if self.lookup_ref_scope(id.name.as_str()) == Some(cur) {
                        self.out.push(Finding {
                            rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                            message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                            start: self.base + report_span.start,
                            end: self.base + report_span.end,
                            edits: Vec::new(),
                        });
                    }
                }
                Expression::StaticMemberExpression(m) => {
                    if let Expression::Identifier(obj_id) = unwrap_parens(&m.object)
                        && self.lookup_to_refs_scope(obj_id.name.as_str()) == Some(cur)
                    {
                        self.out.push(Finding {
                            rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                            message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                            start: self.base + report_span.start,
                            end: self.base + report_span.end,
                            edits: Vec::new(),
                        });
                    }
                }
                Expression::CallExpression(call) => {
                    if let Some(method) = match_ref_creator_call(
                        obj_expr,
                        self.local_to_creator,
                        self.vue_namespaces,
                        self.is_script_setup,
                    ) && method != "toRefs"
                    {
                        self.out.push(Finding {
                            rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                            message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                            start: self.base + call.span.start,
                            end: self.base + call.span.end,
                            edits: Vec::new(),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    impl<'a> Visit<'a> for LossVisitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            match unwrap_parens(&call.callee) {
                Expression::ArrowFunctionExpression(a) if !a.r#async => {
                    self.iife_fn_spans.insert(a.span);
                }
                Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
                    self.iife_fn_spans.insert(f.span);
                }
                _ => {}
            }
            walk::walk_call_expression(self, call);
        }

        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let is_iife = self.iife_fn_spans.contains(&f.span);
            if !is_iife {
                self.push_scope();
            }
            walk::walk_function(self, f, flags);
            if !is_iife {
                self.pop_scope();
            }
        }

        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            let is_iife = self.iife_fn_spans.contains(&f.span);
            if !is_iife {
                self.push_scope();
            }
            walk::walk_arrow_function_expression(self, f);
            if !is_iife {
                self.pop_scope();
            }
        }

        fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
            if let Some(init) = &d.init {
                if let Some(method) = match_ref_creator_call(
                    init,
                    self.local_to_creator,
                    self.vue_namespaces,
                    self.is_script_setup,
                ) {
                    if method == "toRefs" {
                        match &d.id {
                            BindingPattern::BindingIdentifier(id) => {
                                self.define_to_refs(id.name.as_str().to_string());
                            }
                            BindingPattern::ObjectPattern(op) => {
                                for prop in &op.properties {
                                    let val = match &prop.value {
                                        BindingPattern::AssignmentPattern(a) => &a.left,
                                        other => other,
                                    };
                                    if let BindingPattern::BindingIdentifier(id) = val {
                                        self.define_ref(id.name.as_str().to_string());
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if method == "defineModel" {
                        match &d.id {
                            BindingPattern::BindingIdentifier(id) => {
                                self.define_ref(id.name.as_str().to_string());
                            }
                            BindingPattern::ObjectPattern(op)
                                if object_pattern_has_key(op, "value") =>
                            {
                                self.out.push(Finding {
                                    rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                                    message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                                    start: self.base + op.span.start,
                                    end: self.base + op.span.end,
                                    edits: Vec::new(),
                                });
                            }
                            BindingPattern::ArrayPattern(ap) => match ap.elements.first() {
                                Some(oxc_ast::ast::ArrayPatternElement::BindingIdentifier(id)) => {
                                    self.define_ref(id.name.as_str().to_string());
                                }
                                Some(oxc_ast::ast::ArrayPatternElement::ObjectPattern(op))
                                    if object_pattern_has_key(op, "value") =>
                                {
                                    self.out.push(Finding {
                                        rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                                        message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                                        start: self.base + op.span.start,
                                        end: self.base + op.span.end,
                                        edits: Vec::new(),
                                    });
                                }
                                _ => {}
                            },
                            _ => {}
                        }
                    } else {
                        match &d.id {
                            BindingPattern::BindingIdentifier(id) => {
                                self.define_ref(id.name.as_str().to_string());
                            }
                            BindingPattern::ObjectPattern(op)
                                if object_pattern_has_key(op, "value") =>
                            {
                                self.out.push(Finding {
                                    rule: RULE_NO_REF_OBJECT_REACTIVITY_LOSS,
                                    message: "Getting a value from the ref object in the same scope will cause the value to lose reactivity.".to_string(),
                                    start: self.base + op.span.start,
                                    end: self.base + op.span.end,
                                    edits: Vec::new(),
                                });
                            }
                            _ => {}
                        }
                    }
                } else if let BindingPattern::ObjectPattern(op) = &d.id {
                    if let Expression::Identifier(src_id) = unwrap_parens(init)
                        && let Some(sc) = self.lookup_to_refs_scope(src_id.name.as_str())
                    {
                        for prop in &op.properties {
                            let val = match &prop.value {
                                BindingPattern::AssignmentPattern(a) => &a.left,
                                other => other,
                            };
                            if let BindingPattern::BindingIdentifier(id) = val
                                && let Some(map) = self.ref_scopes.last_mut()
                            {
                                map.insert(id.name.as_str().to_string(), sc);
                            }
                        }
                    } else if object_pattern_has_key(op, "value") {
                        self.check_value_read(init, op.span);
                    }
                } else if let BindingPattern::BindingIdentifier(id) = &d.id
                    && let Expression::Identifier(src_id) = unwrap_parens(init)
                    && let Some(sc) = self.lookup_ref_scope(src_id.name.as_str())
                    && let Some(map) = self.ref_scopes.last_mut()
                {
                    map.insert(id.name.as_str().to_string(), sc);
                }
            }
            walk::walk_variable_declarator(self, d);
        }

        fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
            collect_write_member_spans(&expr.left, &mut self.write_member_spans);
            if expr.operator == AssignmentOperator::Assign {
                if let AssignmentTarget::ObjectAssignmentTarget(op) = &expr.left {
                    let has_value = op.properties.iter().any(|p| match p {
                        oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                            id,
                        ) => id.binding.name == "value",
                        oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(
                            p,
                        ) => prop_static_name(&p.name) == Some("value"),
                    });
                    if has_value {
                        self.check_value_read(&expr.right, op.span);
                    }
                } else if let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left
                    && match_ref_creator_call(
                        &expr.right,
                        self.local_to_creator,
                        self.vue_namespaces,
                        self.is_script_setup,
                    )
                    .is_some()
                {
                    self.define_ref(id.name.as_str().to_string());
                }
            }
            walk::walk_assignment_expression(self, expr);
        }

        fn visit_update_expression(&mut self, expr: &UpdateExpression<'a>) {
            if let oxc_ast::ast::SimpleAssignmentTarget::StaticMemberExpression(m) = &expr.argument
            {
                self.write_member_spans.insert(m.span);
            }
            walk::walk_update_expression(self, expr);
        }

        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            if member.property.name == "value" && !self.write_member_spans.contains(&member.span) {
                self.check_value_read(&member.object, member.object.span());
            }
            walk::walk_static_member_expression(self, member);
        }
    }

    let (local_to_creator, vue_namespaces) = collect_vue_ref_imports(program);
    let mut visitor = LossVisitor {
        base,
        local_to_creator: &local_to_creator,
        vue_namespaces: &vue_namespaces,
        is_script_setup,
        next_scope_id: 0,
        scope_stack: vec![0],
        ref_scopes: vec![FxHashMap::default()],
        to_refs_scopes: vec![FxHashMap::default()],
        write_member_spans: FxHashSet::default(),
        iife_fn_spans: FxHashSet::default(),
        out,
    };
    visitor.visit_program(program);
}

fn object_pattern_has_key(op: &ObjectPattern<'_>, name: &str) -> bool {
    op.properties.iter().any(|p| prop_static_name(&p.key) == Some(name))
}

fn collect_write_member_spans(target: &AssignmentTarget<'_>, out: &mut FxHashSet<Span>) {
    match target {
        AssignmentTarget::StaticMemberExpression(m) => {
            out.insert(m.span);
            if let Expression::StaticMemberExpression(inner) = unwrap_parens(&m.object) {
                out.insert(inner.span);
            }
        }
        AssignmentTarget::ComputedMemberExpression(m) => {
            out.insert(m.span);
            if let Expression::StaticMemberExpression(inner) = unwrap_parens(&m.object) {
                out.insert(inner.span);
            }
        }
        AssignmentTarget::ObjectAssignmentTarget(op) => {
            for prop in &op.properties {
                if let oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) =
                    prop
                {
                    collect_write_member_maybe_default(&p.binding, out);
                }
            }
        }
        AssignmentTarget::ArrayAssignmentTarget(ap) => {
            for el in &ap.elements {
                if let Some(target) = el.as_assignment_target_maybe_default() {
                    collect_write_member_maybe_default(target, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_write_member_maybe_default(
    target: &oxc_ast::ast::AssignmentTargetMaybeDefault<'_>,
    out: &mut FxHashSet<Span>,
) {
    match target {
        oxc_ast::ast::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
            collect_write_member_spans(&d.binding, out);
        }
        _ => {
            if let Some(at) = target.as_assignment_target() {
                collect_write_member_spans(at, out);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 3. `vue/no-restricted-call-after-await`
// ---------------------------------------------------------------------------

fn check_no_restricted_call_after_await(
    program: &Program<'_>,
    filename: &str,
    base: u32,
    opts: &NoRestrictedCallAfterAwaitOptions,
    out: &mut Vec<Finding>,
) {
    // Map imported local identifier -> (module_source, imported_export_path).
    // e.g. `import { foo as bar } from 'mod'` -> `"bar"` -> `("mod", ["foo"])`
    // e.g. `import * as ns from 'mod'` -> `"ns"` -> `("mod", [])`
    // e.g. `import def from 'mod'` -> `"def"` -> `("mod", ["default"])`
    let mut imports: FxHashMap<String, (String, Vec<String>)> = FxHashMap::default();
    let file_dir = Path::new(filename).parent().unwrap_or_else(|| Path::new(""));

    for stmt in &program.body {
        let Statement::ImportDeclaration(imp) = stmt else {
            continue;
        };
        if imp.import_kind.is_type() {
            continue;
        }
        let Some(src) = imp.source.value.as_str() else {
            continue;
        };
        let Some(specs) = &imp.specifiers else {
            continue;
        };
        for spec in specs {
            match spec {
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    imports.insert(
                        s.local.name.as_str().to_string(),
                        (src.to_string(), vec!["default".to_string()]),
                    );
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    imports.insert(s.local.name.as_str().to_string(), (src.to_string(), Vec::new()));
                }
                ImportDeclarationSpecifier::ImportSpecifier(s) if !s.import_kind.is_type() => {
                    imports.insert(
                        s.local.name.as_str().to_string(),
                        (src.to_string(), vec![s.imported.name().to_string()]),
                    );
                }
                ImportDeclarationSpecifier::ImportSpecifier(_) => {}
            }
        }
    }

    if imports.is_empty() {
        return;
    }

    run_setup_await_visitor(program, base, file_dir, &imports, opts, out);
}

fn run_setup_await_visitor(
    program: &Program<'_>,
    base: u32,
    file_dir: &Path,
    imports: &FxHashMap<String, (String, Vec<String>)>,
    opts: &NoRestrictedCallAfterAwaitOptions,
    out: &mut Vec<Finding>,
) {
    struct SetupAwaitVisitor<'a> {
        base: u32,
        file_dir: &'a Path,
        imports: &'a FxHashMap<String, (String, Vec<String>)>,
        opts: &'a NoRestrictedCallAfterAwaitOptions,
        out: &'a mut Vec<Finding>,
        /// Stack of `(is_setup_fn, has_seen_await)` for enclosing functions.
        fn_stack: Vec<(bool, bool)>,
    }

    impl SetupAwaitVisitor<'_> {
        fn match_restricted_call(&self, callee: &Expression<'_>) -> Option<String> {
            let mut chain: Vec<String> = Vec::new();
            let mut cur = unwrap_parens(callee);
            loop {
                match cur {
                    Expression::StaticMemberExpression(m) => {
                        chain.push(m.property.name.as_str().to_string());
                        cur = unwrap_parens(&m.object);
                    }
                    Expression::Identifier(id) => {
                        let (mod_src, base_path) = self.imports.get(id.name.as_str())?;
                        chain.reverse();
                        let mut full_path = base_path.clone();
                        full_path.extend(chain);
                        for entry in &self.opts.entries {
                            if module_matches(&entry.module, mod_src, self.file_dir)
                                && entry.path == full_path
                            {
                                let msg = entry.message.clone().unwrap_or_else(|| {
                                    format!(
                                        "`import(\"{mod_src}\").{}` is forbidden after an `await` expression.",
                                        entry.path.join(".")
                                    )
                                });
                                return Some(msg);
                            }
                        }
                        return None;
                    }
                    _ => return None,
                }
            }
        }

        fn visit_setup_function(&mut self, f: &Function<'_>) {
            self.fn_stack.push((true, false));
            if let Some(body) = &f.body {
                self.visit_function_body(body);
            }
            self.fn_stack.pop();
        }

        fn visit_setup_arrow(&mut self, a: &ArrowFunctionExpression<'_>) {
            self.fn_stack.push((true, false));
            match &a.body {
                ArrowFunctionBody::FunctionBody(b) => self.visit_function_body(b),
                _ => {
                    if let Some(e) = a.get_expression() {
                        self.visit_expression(e);
                    }
                }
            }
            self.fn_stack.pop();
        }
    }

    impl<'a> Visit<'a> for SetupAwaitVisitor<'_> {
        fn visit_object_expression(&mut self, obj: &ObjectExpression<'a>) {
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::MethodProperty(m)
                        if prop_static_name(&m.key) == Some("setup") =>
                    {
                        self.visit_setup_function(&m.value);
                    }
                    ObjectPropertyKind::ObjectProperty(p)
                        if prop_static_name(&p.key) == Some("setup") =>
                    {
                        match unwrap_parens(&p.value) {
                            Expression::FunctionExpression(f) => self.visit_setup_function(f),
                            Expression::ArrowFunctionExpression(a) => self.visit_setup_arrow(a),
                            _ => self.visit_expression(&p.value),
                        }
                    }
                    _ => walk::walk_object_property_kind(self, prop),
                }
            }
        }

        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            self.fn_stack.push((false, false));
            walk::walk_function(self, f, flags);
            self.fn_stack.pop();
        }

        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.fn_stack.push((false, false));
            walk::walk_arrow_function_expression(self, f);
            self.fn_stack.pop();
        }

        fn visit_await_expression(&mut self, expr: &AwaitExpression<'a>) {
            walk::walk_await_expression(self, expr);
            if let Some(top) = self.fn_stack.last_mut()
                && top.0
            {
                top.1 = true;
            }
        }

        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if self.fn_stack.last() == Some(&(true, true))
                && let Some(message) = self.match_restricted_call(&call.callee)
            {
                self.out.push(Finding {
                    rule: RULE_NO_RESTRICTED_CALL_AFTER_AWAIT,
                    message,
                    start: self.base + call.span.start,
                    end: self.base + call.span.end,
                    edits: Vec::new(),
                });
            }
            walk::walk_call_expression(self, call);
        }
    }

    let mut visitor = SetupAwaitVisitor {
        base,
        file_dir,
        imports,
        opts,
        out,
        fn_stack: Vec::new(),
    };
    visitor.visit_program(program);
}

fn module_matches(option_mod: &str, import_src: &str, file_dir: &Path) -> bool {
    if option_mod == import_src {
        return true;
    }
    if option_mod.starts_with('.') && import_src.starts_with('.') {
        let a = normalize_path(&file_dir.join(import_src));
        let b = normalize_path(Path::new(option_mod));
        return a == b || a.ends_with(&b);
    }
    false
}

fn normalize_path(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                parts.pop();
            }
            other => parts.push(other.as_os_str().to_string_lossy().to_string()),
        }
    }
    parts.join("/")
}

// ---------------------------------------------------------------------------
// 4. `vue/no-restricted-custom-event`
// ---------------------------------------------------------------------------

fn check_template_restricted_events(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    opts: &NoRestrictedCustomEventOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                check_template_expr_for_emit(Interpolation::expression(node.span), source, opts, out);
            }
            NodeKind::Element(el) => {
                if has_v_pre(el, source) {
                    continue;
                }
                for attr in &el.attributes {
                    if let AttributeKind::Vue(dir) = &attr.kind
                        && let Some(val) = attr.value
                    {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        if matches!(canon, "on" | "bind") {
                            check_template_expr_for_emit(val.span, source, opts, out);
                        }
                    }
                }
                check_template_restricted_events(root, id, source, opts, out);
            }
            _ => {}
        }
    }
}

fn check_template_expr_for_emit(
    span: HtmlSpan,
    source: &str,
    opts: &NoRestrictedCustomEventOptions,
    out: &mut Vec<Finding>,
) {
    struct TmplEmitVisitor<'a> {
        base: u32,
        opts: &'a NoRestrictedCustomEventOptions,
        out: &'a mut Vec<Finding>,
    }
    impl<'a> Visit<'a> for TmplEmitVisitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&call.callee)
                && id.name == "$emit"
                && let Some((name, arg_span)) = first_string_arg(call)
            {
                report_if_restricted_event(name, arg_span, self.base, self.opts, self.out);
            }
            walk::walk_call_expression(self, call);
        }
    }

    let raw = span.slice(source);
    if !raw.contains("$emit") {
        return;
    }
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, trimmed) else {
        return;
    };

    let mut v = TmplEmitVisitor { base, opts, out };
    v.visit_expression(&expr);
}

fn check_script_restricted_events(
    program: &Program<'_>,
    base: u32,
    opts: &NoRestrictedCustomEventOptions,
    out: &mut Vec<Finding>,
) {
    struct ScriptEmitVisitor<'a> {
        base: u32,
        opts: &'a NoRestrictedCustomEventOptions,
        out: &'a mut Vec<Finding>,
        emit_vars: FxHashSet<String>,
        ctx_vars: FxHashSet<String>,
    }

    impl<'a> Visit<'a> for ScriptEmitVisitor<'_> {
        fn visit_object_expression(&mut self, obj: &ObjectExpression<'a>) {
            let mut added_emit = Vec::new();
            let mut added_ctx = Vec::new();
            for prop in &obj.properties {
                let setup_params = match prop {
                    ObjectPropertyKind::MethodProperty(m)
                        if prop_static_name(&m.key) == Some("setup") =>
                    {
                        Some(&m.value.params)
                    }
                    ObjectPropertyKind::ObjectProperty(p)
                        if prop_static_name(&p.key) == Some("setup") =>
                    {
                        match unwrap_parens(&p.value) {
                            Expression::FunctionExpression(f) => Some(&f.params),
                            Expression::ArrowFunctionExpression(a) => Some(&a.params),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some(params) = setup_params
                    && let Some(second) = params.items.get(1)
                {
                    let pat = match &second.pattern {
                        BindingPattern::AssignmentPattern(a) => &a.left,
                        other => other,
                    };
                    match pat {
                        BindingPattern::BindingIdentifier(id) => {
                            let s = id.name.as_str().to_string();
                            if self.ctx_vars.insert(s.clone()) {
                                added_ctx.push(s);
                            }
                        }
                        BindingPattern::ObjectPattern(op) => {
                            for bp in &op.properties {
                                if prop_static_name(&bp.key) == Some("emit")
                                    && let BindingPattern::BindingIdentifier(id) = &bp.value
                                {
                                    let s = id.name.as_str().to_string();
                                    if self.emit_vars.insert(s.clone()) {
                                        added_emit.push(s);
                                    }
                                }
                            }
                        }
                        BindingPattern::ArrayPattern(_) | BindingPattern::AssignmentPattern(_) => {}
                    }
                }
            }
            walk::walk_object_expression(self, obj);
            for s in added_emit {
                self.emit_vars.remove(&s);
            }
            for s in added_ctx {
                self.ctx_vars.remove(&s);
            }
        }

        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let is_emit = match unwrap_parens(&call.callee) {
                Expression::Identifier(id) => self.emit_vars.contains(id.name.as_str()),
                Expression::StaticMemberExpression(m) => {
                    m.property.name == "$emit"
                        || (m.property.name == "emit"
                            && matches!(
                                unwrap_parens(&m.object),
                                Expression::Identifier(id) if self.ctx_vars.contains(id.name.as_str())
                            ))
                }
                _ => false,
            };
            if is_emit && let Some((name, arg_span)) = first_string_arg(call) {
                report_if_restricted_event(name, arg_span, self.base, self.opts, self.out);
            }
            walk::walk_call_expression(self, call);
        }
    }

    let mut visitor = ScriptEmitVisitor {
        base,
        opts,
        out,
        emit_vars: FxHashSet::default(),
        ctx_vars: FxHashSet::default(),
    };
    visitor.visit_program(program);
}

fn report_if_restricted_event(
    name: &str,
    span: Span,
    base: u32,
    opts: &NoRestrictedCustomEventOptions,
    out: &mut Vec<Finding>,
) {
    for entry in &opts.entries {
        if entry.matcher.is_match(name) {
            let message = entry
                .message
                .clone()
                .unwrap_or_else(|| format!("Using `{name}` event is not allowed."));
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_CUSTOM_EVENT,
                message,
                start: base + span.start,
                end: base + span.end,
                edits: Vec::new(),
            });
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// 5. `vue/no-setup-props-reactivity-loss`
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ScopeProps {
    props_vars: FxHashSet<String>,
    prop_vars: FxHashSet<String>,
    scope_name: &'static str,
}

impl ScopeProps {
    fn is_empty(&self) -> bool {
        self.props_vars.is_empty() && self.prop_vars.is_empty()
    }
}

fn check_no_setup_props_reactivity_loss(
    program: &Program<'_>,
    filename: &str,
    base: u32,
    is_sfc: bool,
    is_script_setup: bool,
    out: &mut Vec<Finding>,
) {
    if is_script_setup {
        let mut scope = ScopeProps { scope_name: "<script setup>", ..ScopeProps::default() };
        for stmt in &program.body {
            if let Statement::VariableDeclaration(v) = stmt {
                for d in &v.declarations {
                    if let Some(init) = &d.init
                        && is_define_props_call(init)
                    {
                        collect_define_props_pattern(&d.id, &mut scope, base, out);
                    }
                }
            }
        }
        if !scope.is_empty() {
            check_stmts_props_loss(&program.body, &scope, base, out);
        }
    }

    // Only inspect `setup(props)` on actual Vue component objects.
    let is_jsx = Path::new(filename)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));
    for vo in collect_vue_objects(program, is_sfc, is_jsx) {
        check_vue_object_setup_props_loss(vo.obj, base, out);
    }
}

fn check_vue_object_setup_props_loss(obj: &ObjectExpression<'_>, base: u32, out: &mut Vec<Finding>) {
    for prop in &obj.properties {
        let setup_fn = match prop {
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("setup") => {
                Some((&m.value.params, m.value.body.as_deref(), None))
            }
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("setup") => {
                match unwrap_parens(&p.value) {
                    Expression::FunctionExpression(f) => Some((&f.params, f.body.as_deref(), None)),
                    Expression::ArrowFunctionExpression(a) => match &a.body {
                        ArrowFunctionBody::FunctionBody(b) => {
                            Some((&a.params, Some(b.as_ref()), None))
                        }
                        _ => Some((&a.params, None, a.get_expression())),
                    },
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((params, body, arrow_expr)) = setup_fn
            && let Some(first) = params.items.first()
        {
            let pat = match &first.pattern {
                BindingPattern::AssignmentPattern(a) => &a.left,
                other => other,
            };
            match pat {
                BindingPattern::ObjectPattern(_) | BindingPattern::ArrayPattern(_) => {
                    let s = pat.span();
                    out.push(Finding {
                        rule: RULE_NO_SETUP_PROPS_REACTIVITY_LOSS,
                        message: "Destructuring the `props` will cause the value to lose reactivity."
                            .to_string(),
                        start: base + s.start,
                        end: base + s.end,
                        edits: Vec::new(),
                    });
                }
                BindingPattern::BindingIdentifier(id) => {
                    let mut scope = ScopeProps { scope_name: "setup()", ..ScopeProps::default() };
                    scope.props_vars.insert(id.name.as_str().to_string());
                    if let Some(body) = body {
                        check_stmts_props_loss(&body.statements, &scope, base, out);
                    } else if let Some(expr) = arrow_expr {
                        check_expr_props_loss_top(expr, &scope, base, out);
                    }
                }
                BindingPattern::AssignmentPattern(_) => {}
            }
        }
    }
}

fn is_define_props_call(expr: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return false;
    };
    let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
        return false;
    };
    if id.name == "defineProps" {
        return true;
    }
    if id.name == "withDefaults"
        && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
    {
        return is_define_props_call(first);
    }
    false
}

fn collect_define_props_pattern(
    pat: &BindingPattern<'_>,
    scope: &mut ScopeProps,
    base: u32,
    out: &mut Vec<Finding>,
) {
    let pat = match pat {
        BindingPattern::AssignmentPattern(a) => &a.left,
        other => other,
    };
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            scope.props_vars.insert(id.name.as_str().to_string());
        }
        BindingPattern::ObjectPattern(op) => {
            for prop in &op.properties {
                let val = match &prop.value {
                    BindingPattern::AssignmentPattern(a) => &a.left,
                    other => other,
                };
                match val {
                    BindingPattern::BindingIdentifier(id) => {
                        scope.prop_vars.insert(id.name.as_str().to_string());
                    }
                    BindingPattern::ObjectPattern(_) | BindingPattern::ArrayPattern(_) => {
                        let s = val.span();
                        out.push(Finding {
                            rule: RULE_NO_SETUP_PROPS_REACTIVITY_LOSS,
                            message: "Destructuring the `props` will cause the value to lose reactivity.".to_string(),
                            start: base + s.start,
                            end: base + s.end,
                            edits: Vec::new(),
                        });
                    }
                    BindingPattern::AssignmentPattern(_) => {}
                }
            }
            if let Some(rest) = &op.rest
                && let BindingPattern::BindingIdentifier(id) = &rest.argument
            {
                scope.props_vars.insert(id.name.as_str().to_string());
            }
        }
        BindingPattern::ArrayPattern(_) => {
            let s = pat.span();
            out.push(Finding {
                rule: RULE_NO_SETUP_PROPS_REACTIVITY_LOSS,
                message: "Destructuring the `props` will cause the value to lose reactivity."
                    .to_string(),
                start: base + s.start,
                end: base + s.end,
                edits: Vec::new(),
            });
        }
        BindingPattern::AssignmentPattern(_) => {}
    }
}

fn check_stmts_props_loss(
    stmts: &[Statement<'_>],
    scope: &ScopeProps,
    base: u32,
    out: &mut Vec<Finding>,
) {
    struct CleanRootVisitor<'a> {
        scope: &'a ScopeProps,
        base: u32,
        out: &'a mut Vec<Finding>,
    }

    impl CleanRootVisitor<'_> {
        fn report(&mut self, span: Span) {
            self.out.push(Finding {
                rule: RULE_NO_SETUP_PROPS_REACTIVITY_LOSS,
                message: format!(
                    "Getting a value from the `props` in root scope of `{}` will cause the value to lose reactivity.",
                    self.scope.scope_name
                ),
                start: self.base + span.start,
                end: self.base + span.end,
                edits: Vec::new(),
            });
        }

        fn verify_binding_rhs(&mut self, is_pattern: bool, left_span: Span, right: &Expression<'_>) {
            let right_unwrapped = unwrap_parens(right);
            if matches!(
                right_unwrapped,
                Expression::ObjectExpression(_) | Expression::ArrayExpression(_)
            ) && expr_accesses_props(right_unwrapped, self.scope)
            {
                self.report(right_unwrapped.span());
                return;
            }
            let mut root_expr = right_unwrapped;
            let mut is_member_chain = false;
            loop {
                match root_expr {
                    Expression::StaticMemberExpression(m) => {
                        is_member_chain = true;
                        root_expr = unwrap_parens(&m.object);
                    }
                    Expression::ComputedMemberExpression(m) => {
                        is_member_chain = true;
                        root_expr = unwrap_parens(&m.object);
                    }
                    Expression::ChainExpression(c) => match &c.expression {
                        oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                            is_member_chain = true;
                            root_expr = unwrap_parens(&m.object);
                        }
                        oxc_ast::ast::ChainElement::ComputedMemberExpression(m) => {
                            is_member_chain = true;
                            root_expr = unwrap_parens(&m.object);
                        }
                        _ => break,
                    },
                    _ => break,
                }
            }
            let mut candidates: Vec<&Expression<'_>> = Vec::new();
            match root_expr {
                Expression::TemplateLiteral(t) => candidates.extend(t.expressions.iter()),
                Expression::ConditionalExpression(c) => {
                    candidates.push(&c.test);
                    candidates.push(&c.consequent);
                    candidates.push(&c.alternate);
                }
                Expression::Identifier(_) => candidates.push(root_expr),
                _ => {}
            }
            if is_pattern
                && candidates.iter().any(|e| {
                    matches!(
                        unwrap_parens(e),
                        Expression::Identifier(id) if self.scope.props_vars.contains(id.name.as_str())
                    )
                })
            {
                self.report(left_span);
                return;
            }
            for c in &candidates {
                if expr_accesses_props(c, self.scope) {
                    self.report(c.span());
                    return;
                }
            }
            if is_member_chain && expr_accesses_props(right_unwrapped, self.scope) {
                self.report(root_expr.span());
            }
        }
    }

    impl<'a> Visit<'a> for CleanRootVisitor<'_> {
        fn visit_function(&mut self, _f: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _f: &ArrowFunctionExpression<'a>) {}

        fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
            if let Some(init) = &d.init
                && !is_define_props_call(init)
            {
                let is_pat = matches!(
                    d.id,
                    BindingPattern::ObjectPattern(_) | BindingPattern::ArrayPattern(_)
                );
                self.verify_binding_rhs(is_pat, d.id.span(), init);
            }
            walk::walk_variable_declarator(self, d);
        }

        fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
            let is_pat = matches!(
                expr.left,
                AssignmentTarget::ObjectAssignmentTarget(_)
                    | AssignmentTarget::ArrayAssignmentTarget(_)
            );
            self.verify_binding_rhs(is_pat, expr.left.span(), &expr.right);
            walk::walk_assignment_expression(self, expr);
        }

        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let is_macro = matches!(
                unwrap_parens(&call.callee),
                Expression::Identifier(id) if matches!(id.name.as_str(), "defineProps" | "withDefaults")
            );
            if !is_macro {
                let accessed = expr_accesses_props(&call.callee, self.scope)
                    || call
                        .arguments
                        .iter()
                        .filter_map(Argument::as_expression)
                        .any(|e| expr_accesses_props(e, self.scope));
                if accessed {
                    self.report(call.span);
                }
            }
            walk::walk_call_expression(self, call);
        }
    }

    let mut visitor = CleanRootVisitor { scope, base, out };
    for stmt in stmts {
        visitor.visit_statement(stmt);
    }
}

fn check_expr_props_loss_top(
    expr: &Expression<'_>,
    scope: &ScopeProps,
    base: u32,
    out: &mut Vec<Finding>,
) {
    if let Expression::CallExpression(call) = unwrap_parens(expr) {
        let accessed = expr_accesses_props(&call.callee, scope)
            || call
                .arguments
                .iter()
                .filter_map(Argument::as_expression)
                .any(|e| expr_accesses_props(e, scope));
        if accessed {
            out.push(Finding {
                rule: RULE_NO_SETUP_PROPS_REACTIVITY_LOSS,
                message: format!(
                    "Getting a value from the `props` in root scope of `{}` will cause the value to lose reactivity.",
                    scope.scope_name
                ),
                start: base + call.span.start,
                end: base + call.span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn expr_accesses_props(expr: &Expression<'_>, scope: &ScopeProps) -> bool {
    struct Finder<'a> {
        scope: &'a ScopeProps,
        found: bool,
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_function(&mut self, _f: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _f: &ArrowFunctionExpression<'a>) {}

        fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&m.object)
                && self.scope.props_vars.contains(id.name.as_str())
            {
                self.found = true;
                return;
            }
            walk::walk_static_member_expression(self, m);
        }

        fn visit_computed_member_expression(
            &mut self,
            m: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            if let Expression::Identifier(id) = unwrap_parens(&m.object)
                && self.scope.props_vars.contains(id.name.as_str())
            {
                self.found = true;
                return;
            }
            walk::walk_computed_member_expression(self, m);
        }

        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if self.scope.prop_vars.contains(id.name.as_str()) {
                self.found = true;
            }
        }
    }
    let mut finder = Finder { scope, found: false };
    finder.visit_expression(expr);
    finder.found
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn prop_static_name<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StaticStringLiteral(lit) => lit.value.as_str(),
        _ => None,
    }
}

fn first_string_arg<'a>(call: &'a CallExpression<'a>) -> Option<(&'a str, Span)> {
    let first = call.arguments.first()?.as_expression()?;
    match unwrap_parens(first) {
        Expression::StringLiteral(s) => s.value.as_str().map(|v| (v, s.span)),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref().and_then(|c| c.as_str()))
            .map(|v| (v, t.span)),
        _ => None,
    }
}

fn arg_is_string_lit(arg: &Argument<'_>) -> bool {
    let Some(e) = arg.as_expression() else {
        return false;
    };
    match unwrap_parens(e) {
        Expression::StringLiteral(_) => true,
        Expression::TemplateLiteral(t) => t.expressions.is_empty(),
        _ => false,
    }
}

fn script_source_type(lang: Option<&str>) -> SourceType {
    match lang {
        Some("ts") => SourceType::ts(),
        Some("tsx") => SourceType::tsx(),
        Some("jsx") => SourceType::jsx(),
        _ => SourceType::mjs(),
    }
}

fn array_elem_binding_pattern<'a>(
    elem: &'a oxc_ast::ast::ArrayPatternElement<'a>,
) -> Option<&'a BindingPattern<'a>> {
    elem.as_binding_pattern()
}
