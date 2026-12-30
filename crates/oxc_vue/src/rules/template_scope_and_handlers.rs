//! Template scope & event handler style rules:
//! - `vue/no-template-shadow`
//! - `vue/v-on-handler-style`

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, ExportDefaultDeclarationKind, Expression,
    ImportDeclarationSpecifier, ObjectExpression, ObjectPropertyKind, PropertyKey, Statement,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{AttributeKind, Element, NodeId, NodeKind, Quote, Root},
};
use oxc_parser::{ParseOptions, Source};
use oxc_span::GetSpan;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    expr::{
        collect_referenced_identifiers, extract_slot_binding_names, extract_v_for_binding_names,
        parse_expression, script_source_type, split_v_for_raw, unwrap_parens,
    },
    sfc::{SfcDocument, has_v_pre},
};

pub const RULE_NO_TEMPLATE_SHADOW: &str = "vue/no-template-shadow";
pub const RULE_V_ON_HANDLER_STYLE: &str = "vue/v-on-handler-style";

// ---------------------------------------------------------------------------
// Options: `vue/no-template-shadow`
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawNoTemplateShadowOptions {
    allow: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoTemplateShadowOptions {
    pub allow: FxHashSet<String>,
}

impl NoTemplateShadowOptions {
    /// Parse ESLint options `[{ allow?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoTemplateShadowOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { allow: parsed.allow.into_iter().collect() })
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/v-on-handler-style`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandlerKind {
    Method,
    Inline,
    InlineFunction,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawVOnHandlerSecond {
    ignore_includes_comment: bool,
}

#[derive(Debug, Clone)]
pub struct VOnHandlerStyleOptions {
    pub allows: Vec<HandlerKind>,
    pub ignore_includes_comment: bool,
}

impl Default for VOnHandlerStyleOptions {
    fn default() -> Self {
        Self {
            allows: vec![HandlerKind::Method, HandlerKind::InlineFunction],
            ignore_includes_comment: false,
        }
    }
}

impl VOnHandlerStyleOptions {
    /// Parse ESLint options `[kind | [kind1, kind2], { ignoreIncludesComment?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 2 {
            return Err(format!("Expected at most 2 options, received {}.", raw.len()));
        }
        let allows = if raw[0].is_string() {
            let kind: HandlerKind =
                serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
            if kind == HandlerKind::Method {
                return Err("Single string option must be 'inline' or 'inline-function'.".to_string());
            }
            vec![kind]
        } else if raw[0].is_array() {
            let arr: Vec<HandlerKind> =
                serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
            if arr.len() != 2
                || arr[0] == arr[1]
                || !matches!(arr[0], HandlerKind::Method | HandlerKind::Inline)
                || !matches!(arr[1], HandlerKind::Inline | HandlerKind::InlineFunction)
            {
                return Err("Invalid v-on-handler-style tuple option.".to_string());
            }
            arr
        } else {
            return Err("Expected string or 2-element array for first option.".to_string());
        };

        let ignore_includes_comment = if let Some(sec) = raw.get(1) {
            let parsed: RawVOnHandlerSecond =
                serde_json::from_value(sec.clone()).map_err(|error| error.to_string())?;
            parsed.ignore_includes_comment
        } else {
            false
        };

        Ok(Self { allows, ignore_includes_comment })
    }
}

// ---------------------------------------------------------------------------
// `vue/no-template-shadow`
// ---------------------------------------------------------------------------

pub fn check_no_template_shadow(
    doc: &SfcDocument<'_>,
    options: &NoTemplateShadowOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };

    let js_vars = collect_script_template_vars(doc);
    let mut scope_stack: Vec<Vec<String>> = Vec::new();
    walk_shadow(root, template_id, doc.source, &js_vars, options, &mut scope_stack, out);
}

fn walk_shadow(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    js_vars: &FxHashSet<String>,
    options: &NoTemplateShadowOptions,
    scope_stack: &mut Vec<Vec<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let declared = collect_element_declared_var_spans(element, source);
        let mut own_added = Vec::new();

        for (var_name, span) in declared {
            if options.allow.contains(&var_name) {
                continue;
            }
            let shadowed = js_vars.contains(&var_name)
                || scope_stack.iter().any(|s| s.iter().any(|v| v == &var_name))
                || own_added.iter().any(|v| v == &var_name);
            if shadowed {
                out.push(Finding {
                    rule: RULE_NO_TEMPLATE_SHADOW,
                    message: format!("Variable '{var_name}' is already declared in the upper scope."),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            } else {
                own_added.push(var_name);
            }
        }

        let pushed = !own_added.is_empty();
        if pushed {
            scope_stack.push(own_added);
        }
        walk_shadow(root, id, source, js_vars, options, scope_stack, out);
        if pushed {
            scope_stack.pop();
        }
    }
}

fn collect_element_declared_var_spans(element: &Element<'_>, source: &str) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    for attr in &element.attributes {
        let Some(val) = attr.value else {
            continue;
        };
        let raw = val.span.slice(source);
        match &attr.kind {
            AttributeKind::Vue(dir) => match dir.name.slice(source) {
                "for" => {
                    if let Some((lhs, _)) = split_v_for_raw(raw) {
                        let lhs_trimmed = lhs.trim();
                        let inner = lhs_trimmed
                            .strip_prefix('(')
                            .and_then(|s| s.strip_suffix(')'))
                            .unwrap_or(lhs_trimmed);
                        let rel = inner.as_ptr() as usize - raw.as_ptr() as usize;
                        collect_params_with_spans(
                            inner,
                            val.span.start + u32::try_from(rel).unwrap_or(0),
                            &mut out,
                        );
                    }
                }
                "slot" | "#" => {
                    let trimmed = raw.trim();
                    let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
                    collect_params_with_spans(
                        trimmed,
                        val.span.start + u32::try_from(rel).unwrap_or(0),
                        &mut out,
                    );
                }
                _ => {}
            },
            AttributeKind::Plain
                if matches!(attr.name.slice(source), "slot-scope" | "scope") =>
            {
                let trimmed = raw.trim();
                let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
                collect_params_with_spans(
                    trimmed,
                    val.span.start + u32::try_from(rel).unwrap_or(0),
                    &mut out,
                );
            }
            _ => {}
        }
    }
    out
}

fn collect_params_with_spans(params_str: &str, base: u32, out: &mut Vec<(String, Span)>) {
    if params_str.is_empty() {
        return;
    }
    let wrapped = format!("function _({params_str}) {{}}");
    let allocator = Allocator::default();
    let parsed = Source::from_str(&wrapped, oxc_span::SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    if let Some(Statement::FunctionDeclaration(func)) = parsed.program.body.first() {
        for param in &func.params.items {
            collect_binding_pattern_spans(&param.pattern, base, 11, out);
        }
    }
}

fn collect_binding_pattern_spans(
    pattern: &BindingPattern<'_>,
    base: u32,
    prefix_len: u32,
    out: &mut Vec<(String, Span)>,
) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => {
            let start = base + id.span.start.saturating_sub(prefix_len);
            let end = base + id.span.end.saturating_sub(prefix_len);
            out.push((id.name.as_str().to_string(), Span::new(start, end)));
        }
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collect_binding_pattern_spans(&prop.value, base, prefix_len, out);
            }
            if let Some(rest) = &obj.rest {
                collect_binding_pattern_spans(&rest.argument, base, prefix_len, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for el in &arr.elements {
                if let Some(pat) = el.as_binding_pattern() {
                    collect_binding_pattern_spans(pat, base, prefix_len, out);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_binding_pattern_spans(&rest.argument, base, prefix_len, out);
            }
        }
        BindingPattern::AssignmentPattern(assign) => {
            collect_binding_pattern_spans(&assign.left, base, prefix_len, out);
        }
    }
}

fn collect_script_template_vars(doc: &SfcDocument<'_>) -> FxHashSet<String> {
    let mut vars = FxHashSet::default();

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed =
            Source::from_str(script.content, script_source_type(script.lang), &allocator).parse();

        if script.setup {
            for stmt in &parsed.program.body {
                match stmt {
                    Statement::ImportDeclaration(import) => {
                        if import.import_kind.is_type() {
                            continue;
                        }
                        if let Some(specs) = &import.specifiers {
                            for spec in specs {
                                match spec {
                                    ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                        vars.insert(s.local.name.as_str().to_string());
                                    }
                                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                        vars.insert(s.local.name.as_str().to_string());
                                    }
                                    ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                        if !s.import_kind.is_type() {
                                            vars.insert(s.local.name.as_str().to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Statement::VariableDeclaration(decl) => {
                        for d in &decl.declarations {
                            collect_binding_names(&d.id, &mut vars);
                        }
                    }
                    Statement::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            vars.insert(id.name.as_str().to_string());
                        }
                    }
                    Statement::ClassDeclaration(c) => {
                        if let Some(id) = &c.id {
                            vars.insert(id.name.as_str().to_string());
                        }
                    }
                    Statement::TSEnumDeclaration(e) => {
                        vars.insert(e.id.name.as_str().to_string());
                    }
                    _ => {}
                }
            }
            // Also collect `defineProps(...)` prop names (array/object/TS type literal).
            let mut prop_collector = SetupPropsCollector { vars: &mut vars };
            prop_collector.visit_program(&parsed.program);
        } else {
            let mut opt_collector = OptionsVarCollector { vars: &mut vars };
            for stmt in &parsed.program.body {
                if let Statement::ExportDefaultDeclaration(exp) = stmt
                    && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &exp.declaration
                {
                    opt_collector.collect_from_component_obj(obj);
                }
            }
            opt_collector.visit_program(&parsed.program);
        }
    }

    vars
}

struct SetupPropsCollector<'a> {
    vars: &'a mut FxHashSet<String>,
}

impl<'a> Visit<'a> for SetupPropsCollector<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(id) = &call.callee
            && id.name == "defineProps"
        {
            if let Some(arg) = call.arguments.first() {
                match arg {
                    Argument::ArrayExpression(arr) => {
                        for el in &arr.elements {
                            if let Some(Expression::StringLiteral(lit)) = el.as_expression()
                                && let Some(name) = lit.value.as_str()
                            {
                                self.vars.insert(name.to_string());
                            }
                        }
                    }
                    Argument::ObjectExpression(obj) => {
                        collect_object_prop_names(obj, self.vars);
                    }
                    _ => {}
                }
            }
            if let Some(type_args) = &call.type_arguments
                && let Some(oxc_ast::ast::TSType::TSTypeLiteral(lit)) = type_args.params.first()
            {
                for member in &lit.members {
                    if let oxc_ast::ast::TSSignature::TSPropertySignature(ps) = member
                        && let Some(name) = property_key_static_name(&ps.key)
                    {
                        self.vars.insert(name.to_string());
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

struct OptionsVarCollector<'a> {
    vars: &'a mut FxHashSet<String>,
}

impl OptionsVarCollector<'_> {
    fn collect_from_component_obj(&mut self, obj: &ObjectExpression<'_>) {
        for prop in &obj.properties {
            match prop {
                ObjectPropertyKind::ObjectProperty(p) => {
                    let Some(group) = property_key_static_name(&p.key) else {
                        continue;
                    };
                    match group {
                        "props" | "inject" => match unwrap_parens(&p.value) {
                            Expression::ArrayExpression(arr) => {
                                for el in &arr.elements {
                                    if let Some(Expression::StringLiteral(lit)) = el.as_expression()
                                        && let Some(name) = lit.value.as_str()
                                    {
                                        self.vars.insert(name.to_string());
                                    }
                                }
                            }
                            Expression::ObjectExpression(inner) => {
                                collect_object_prop_names(inner, self.vars);
                            }
                            _ => {}
                        },
                        "computed" | "methods" => {
                            if let Expression::ObjectExpression(inner) = unwrap_parens(&p.value) {
                                collect_object_prop_names(inner, self.vars);
                            }
                        }
                        "data" | "asyncData" | "setup" => match unwrap_parens(&p.value) {
                            Expression::ObjectExpression(inner) => {
                                collect_object_prop_names(inner, self.vars);
                            }
                            Expression::FunctionExpression(f) => {
                                if let Some(body) = &f.body {
                                    collect_returned_object_keys(&body.statements, self.vars);
                                }
                            }
                            Expression::ArrowFunctionExpression(arrow) => {
                                if let Some(expr) = arrow.get_expression() {
                                    if let Expression::ObjectExpression(inner) = unwrap_parens(expr)
                                    {
                                        collect_object_prop_names(inner, self.vars);
                                    }
                                } else if let oxc_ast::ast::ArrowFunctionBody::FunctionBody(body) =
                                    &arrow.body
                                {
                                    collect_returned_object_keys(&body.statements, self.vars);
                                }
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
                ObjectPropertyKind::MethodProperty(m) => {
                    let Some(group) = property_key_static_name(&m.key) else {
                        continue;
                    };
                    if matches!(group, "data" | "asyncData" | "setup")
                        && let Some(body) = &m.value.body
                    {
                        collect_returned_object_keys(&body.statements, self.vars);
                    }
                }
                ObjectPropertyKind::SpreadProperty(_) => {}
            }
        }
    }
}

impl<'a> Visit<'a> for OptionsVarCollector<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let is_vue_wrapper = match &call.callee {
            Expression::Identifier(id) => {
                matches!(id.name.as_str(), "defineComponent" | "defineNuxtComponent")
            }
            Expression::StaticMemberExpression(m) => m.property.name == "extend",
            _ => false,
        };
        if is_vue_wrapper && let Some(Argument::ObjectExpression(obj)) = call.arguments.first() {
            self.collect_from_component_obj(obj);
        }
        walk::walk_call_expression(self, call);
    }
}

fn collect_returned_object_keys(stmts: &[Statement<'_>], out: &mut FxHashSet<String>) {
    for stmt in stmts {
        if let Statement::ReturnStatement(ret) = stmt
            && let Some(arg) = &ret.argument
            && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
        {
            collect_object_prop_names(obj, out);
        }
    }
}

fn collect_object_prop_names(obj: &ObjectExpression<'_>, out: &mut FxHashSet<String>) {
    for prop in &obj.properties {
        let key = match prop {
            ObjectPropertyKind::ObjectProperty(p) => &p.key,
            ObjectPropertyKind::MethodProperty(m) => &m.key,
            ObjectPropertyKind::SpreadProperty(_) => continue,
        };
        if let Some(name) = property_key_static_name(key) {
            out.insert(name.to_string());
        }
    }
}

fn property_key_static_name<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StaticStringLiteral(lit) | PropertyKey::StringLiteral(lit) => {
            lit.value.as_str()
        }
        _ => None,
    }
}

fn collect_binding_names(pat: &BindingPattern<'_>, out: &mut FxHashSet<String>) {
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            out.insert(id.name.as_str().to_string());
        }
        BindingPattern::ObjectPattern(obj) => {
            for p in &obj.properties {
                collect_binding_names(&p.value, out);
            }
            if let Some(rest) = &obj.rest {
                collect_binding_names(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for el in &arr.elements {
                if let Some(p) = el.as_binding_pattern() {
                    collect_binding_names(p, out);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_binding_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(a) => collect_binding_names(&a.left, out),
    }
}

// ---------------------------------------------------------------------------
// `vue/v-on-handler-style`
// ---------------------------------------------------------------------------

pub fn check_v_on_handler_style(
    doc: &SfcDocument<'_>,
    options: &VOnHandlerStyleOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };

    let method_param_counts = if options.allows.contains(&HandlerKind::Method) {
        collect_method_param_counts(doc)
    } else {
        FxHashMap::default()
    };

    let mut upper_vars: Vec<Vec<String>> = Vec::new();
    walk_v_on_handler_style(
        root,
        template_id,
        doc.source,
        options,
        &method_param_counts,
        &mut upper_vars,
        out,
    );
}

fn walk_v_on_handler_style(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    options: &VOnHandlerStyleOptions,
    method_param_counts: &FxHashMap<String, Option<usize>>,
    upper_vars: &mut Vec<Vec<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let own_vars = collect_element_vars_flat(element, source);
        let pushed = !own_vars.is_empty();
        if pushed {
            upper_vars.push(own_vars);
        }

        for attr in &element.attributes {
            let AttributeKind::Vue(dir) = &attr.kind else {
                continue;
            };
            if !matches!(dir.name.slice(source), "on" | "@") || dir.argument.is_none() {
                continue;
            }
            let Some(val) = attr.value else {
                continue;
            };
            check_single_v_on_handler(
                val,
                source,
                options,
                method_param_counts,
                upper_vars,
                out,
            );
        }

        walk_v_on_handler_style(root, id, source, options, method_param_counts, upper_vars, out);

        if pushed {
            upper_vars.pop();
        }
    }
}

fn check_single_v_on_handler(
    val: oxc_htmlish_parser::ast::AttributeValue,
    source: &str,
    options: &VOnHandlerStyleOptions,
    method_param_counts: &FxHashMap<String, Option<usize>>,
    upper_vars: &[Vec<String>],
    out: &mut Vec<Finding>,
) {
    let raw = val.span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed_raw = raw.trim();
    if trimmed_raw.is_empty() {
        return;
    }
    let decoded_owned;
    let trimmed: &str = if trimmed_raw.contains("&#") {
        decoded_owned = decode_numeric_char_refs(trimmed_raw);
        &decoded_owned
    } else {
        trimmed_raw
    };
    let has_quote = val.quote != Quote::None;
    let base = val.span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();

    // 1. Try parsing as expression first to detect bare Identifier (method) or Arrow/Function (inline-function).
    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        let unwrapped = unwrap_parens(&expr);
        match unwrapped {
            Expression::Identifier(id) => {
                if options.allows[0] == HandlerKind::Method {
                    return;
                }
                let s = id.span;
                for &allow in &options.allows {
                    match allow {
                        HandlerKind::Inline => {
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message: "Prefer inline handler over method handler in v-on."
                                    .to_string(),
                                start: base + s.start,
                                end: base + s.end,
                                edits: Vec::new(),
                            });
                            return;
                        }
                        HandlerKind::InlineFunction => {
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message:
                                    "Prefer inline function over method handler in v-on."
                                        .to_string(),
                                start: base + s.start,
                                end: base + s.end,
                                edits: Vec::new(),
                            });
                            return;
                        }
                        HandlerKind::Method => {}
                    }
                }
                return;
            }
            Expression::ArrowFunctionExpression(arrow) => {
                if options.allows[0] == HandlerKind::InlineFunction {
                    return;
                }
                let has_comment = has_js_comment(raw);
                let refs = collect_referenced_identifiers(unwrapped);
                let uses_upper = upper_vars.iter().any(|s| s.iter().any(|v| refs.contains(v)));
                let s = unwrapped.span();
                let node_span = Span::new(base + s.start, base + s.end);
                for &allow in &options.allows {
                    match allow {
                        HandlerKind::Method => {
                            if options.ignore_includes_comment && has_comment {
                                continue;
                            }
                            let id_call = if let Some(body_expr) = arrow.get_expression() {
                                extract_identifier_call(body_expr)
                            } else if let oxc_ast::ast::ArrowFunctionBody::FunctionBody(body) =
                                &arrow.body
                            {
                                extract_identifier_call_from_stmts(&body.statements)
                            } else {
                                None
                            };
                            let same_params = id_call.is_some_and(|c| {
                                params_match_args(&arrow.params.items, arrow.params.rest.is_some(), c)
                            });
                            if (!same_params) && uses_upper {
                                continue;
                            }
                            let edits = if !has_comment
                                && same_params
                                && let Some(c) = id_call
                                && let Expression::Identifier(callee_id) = &c.callee
                                && method_param_counts.get(callee_id.name.as_str()).copied().flatten()
                                    == Some(c.arguments.len())
                            {
                                vec![Edit {
                                    start: val.span.start,
                                    end: val.span.end,
                                    text: callee_id.name.as_str().to_string(),
                                }]
                            } else {
                                Vec::new()
                            };
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message: if id_call.is_some() {
                                    "Prefer method handler over inline function in v-on.".to_string()
                                } else {
                                    "Prefer method handler over inline function in v-on. Note that you may need to create a new method.".to_string()
                                },
                                start: node_span.start,
                                end: node_span.end,
                                edits,
                            });
                            return;
                        }
                        HandlerKind::Inline => {
                            if arrow.r#async {
                                continue;
                            }
                            let use_inline_fn_for_payload = options.allows[0] == HandlerKind::Inline
                                && options.allows.contains(&HandlerKind::InlineFunction);
                            let param_count = arrow.params.items.len()
                                + usize::from(arrow.params.rest.is_some());
                            if use_inline_fn_for_payload && param_count > 0 {
                                continue;
                            }
                            let edits = if param_count == 0 {
                                let body_span = arrow.body.span();
                                let mut text =
                                    &trimmed[body_span.start as usize..body_span.end as usize];
                                if arrow.get_expression().is_none()
                                    && text.starts_with('{')
                                    && text.ends_with('}')
                                {
                                    text = &text[1..text.len() - 1];
                                }
                                vec![Edit {
                                    start: node_span.start,
                                    end: node_span.end,
                                    text: text.to_string(),
                                }]
                            } else {
                                Vec::new()
                            };
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message: if param_count > 1 {
                                    "Prefer inline handler over inline function in v-on. Note that the custom event must be changed to a single payload.".to_string()
                                } else {
                                    "Prefer inline handler over inline function in v-on.".to_string()
                                },
                                start: node_span.start,
                                end: node_span.end,
                                edits,
                            });
                            return;
                        }
                        HandlerKind::InlineFunction => {}
                    }
                }
                return;
            }
            Expression::FunctionExpression(func) => {
                if options.allows[0] == HandlerKind::InlineFunction {
                    return;
                }
                let has_comment = has_js_comment(raw);
                let refs = collect_referenced_identifiers(unwrapped);
                let uses_upper = upper_vars.iter().any(|s| s.iter().any(|v| refs.contains(v)));
                let s = unwrapped.span();
                let node_span = Span::new(base + s.start, base + s.end);
                for &allow in &options.allows {
                    match allow {
                        HandlerKind::Method => {
                            if options.ignore_includes_comment && has_comment {
                                continue;
                            }
                            let id_call = func
                                .body
                                .as_ref()
                                .and_then(|b| extract_identifier_call_from_stmts(&b.statements));
                            let same_params = id_call.is_some_and(|c| {
                                params_match_args(&func.params.items, func.params.rest.is_some(), c)
                            });
                            if !same_params && uses_upper {
                                continue;
                            }
                            let edits = if !has_comment
                                && same_params
                                && let Some(c) = id_call
                                && let Expression::Identifier(callee_id) = &c.callee
                                && method_param_counts.get(callee_id.name.as_str()).copied().flatten()
                                    == Some(c.arguments.len())
                            {
                                vec![Edit {
                                    start: val.span.start,
                                    end: val.span.end,
                                    text: callee_id.name.as_str().to_string(),
                                }]
                            } else {
                                Vec::new()
                            };
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message: if id_call.is_some() {
                                    "Prefer method handler over inline function in v-on.".to_string()
                                } else {
                                    "Prefer method handler over inline function in v-on. Note that you may need to create a new method.".to_string()
                                },
                                start: node_span.start,
                                end: node_span.end,
                                edits,
                            });
                            return;
                        }
                        HandlerKind::Inline => {
                            if func.r#async {
                                continue;
                            }
                            let use_inline_fn_for_payload = options.allows[0] == HandlerKind::Inline
                                && options.allows.contains(&HandlerKind::InlineFunction);
                            let param_count = func.params.items.len()
                                + usize::from(func.params.rest.is_some());
                            if use_inline_fn_for_payload && param_count > 0 {
                                continue;
                            }
                            let edits = if param_count == 0
                                && let Some(body) = &func.body
                            {
                                let bs = body.span;
                                let mut text = &trimmed[bs.start as usize..bs.end as usize];
                                if text.starts_with('{') && text.ends_with('}') {
                                    text = &text[1..text.len() - 1];
                                }
                                vec![Edit {
                                    start: node_span.start,
                                    end: node_span.end,
                                    text: text.to_string(),
                                }]
                            } else {
                                Vec::new()
                            };
                            out.push(Finding {
                                rule: RULE_V_ON_HANDLER_STYLE,
                                message: if param_count > 1 {
                                    "Prefer inline handler over inline function in v-on. Note that the custom event must be changed to a single payload.".to_string()
                                } else {
                                    "Prefer inline handler over inline function in v-on.".to_string()
                                },
                                start: node_span.start,
                                end: node_span.end,
                                edits,
                            });
                            return;
                        }
                        HandlerKind::InlineFunction => {}
                    }
                }
                return;
            }
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_) => {
                // Member expression like `foo.bar` is treated as a method handler by Vue (not VOnExpression).
                return;
            }
            _ => {}
        }
    }

    // 2. Otherwise it is an inline statement handler (`VOnExpression`).
    let stmt_alloc = Allocator::default();
    let parsed = Source::from_str(trimmed, oxc_span::SourceType::ts(), &stmt_alloc)
        .parse_with_options(ParseOptions {
            allow_return_outside_function: true,
            ..ParseOptions::default()
        });
    if !parsed.diagnostics.is_empty() || parsed.program.body.is_empty() {
        return;
    }

    let first_stmt = &parsed.program.body[0];
    let last_stmt = parsed.program.body.last().expect("non-empty body");
    let v_on_start = base + first_stmt.span().start;
    let v_on_end = base + last_stmt.span().end;
    let has_comment = has_js_comment(raw);

    let mut refs = FxHashSet::default();
    let mut ref_visitor = ProgramRefCollector { refs: &mut refs };
    ref_visitor.visit_program(&parsed.program);
    let has_event = refs.contains("$event");
    let uses_upper = upper_vars.iter().any(|s| s.iter().any(|v| refs.contains(v)));

    let use_inline_fn_for_payload = options.allows[0] == HandlerKind::Inline
        && options.allows.contains(&HandlerKind::InlineFunction);

    if options.allows[0] == HandlerKind::Inline {
        if use_inline_fn_for_payload && has_event {
            out.push(Finding {
                rule: RULE_V_ON_HANDLER_STYLE,
                message: "Prefer inline function over inline handler in v-on. Note that `$event` must be replaced with a parameter of the inline function.".to_string(),
                start: v_on_start,
                end: v_on_end,
                edits: Vec::new(),
            });
        }
        return;
    }

    for &allow in &options.allows {
        match allow {
            HandlerKind::Method => {
                if options.ignore_includes_comment && has_comment {
                    continue;
                }
                let id_call = extract_identifier_call_from_stmts(&parsed.program.body);
                if id_call.is_none_or(|c| !c.arguments.is_empty()) && uses_upper {
                    continue;
                }
                let edits = if !has_comment
                    && let Some(c) = id_call
                    && c.arguments.is_empty()
                    && let Expression::Identifier(callee_id) = &c.callee
                    && method_param_counts.get(callee_id.name.as_str()).copied().flatten() == Some(0)
                {
                    vec![Edit {
                        start: val.span.start,
                        end: val.span.end,
                        text: callee_id.name.as_str().to_string(),
                    }]
                } else {
                    Vec::new()
                };
                out.push(Finding {
                    rule: RULE_V_ON_HANDLER_STYLE,
                    message: if id_call.is_some() {
                        "Prefer method handler over inline handler in v-on.".to_string()
                    } else {
                        "Prefer method handler over inline handler in v-on. Note that you may need to create a new method.".to_string()
                    },
                    start: v_on_start,
                    end: v_on_end,
                    edits,
                });
                return;
            }
            HandlerKind::InlineFunction => {
                let edits = if !has_event && has_quote {
                    let is_braced = trimmed.starts_with('{') && trimmed.ends_with('}');
                    let is_single_expr_no_semi = parsed.program.body.len() == 1
                        && matches!(parsed.program.body[0], Statement::ExpressionStatement(_))
                        && !trimmed.ends_with(';');
                    let mut e = vec![Edit {
                        start: val.span.start,
                        end: val.span.start,
                        text: "() => ".to_string(),
                    }];
                    if !is_braced && !is_single_expr_no_semi {
                        e.push(Edit { start: v_on_start, end: v_on_start, text: "{".to_string() });
                        e.push(Edit { start: v_on_end, end: v_on_end, text: "}".to_string() });
                    }
                    e
                } else {
                    Vec::new()
                };
                out.push(Finding {
                    rule: RULE_V_ON_HANDLER_STYLE,
                    message: if has_event {
                        "Prefer inline function over inline handler in v-on. Note that `$event` must be replaced with a parameter of the inline function.".to_string()
                    } else {
                        "Prefer inline function over inline handler in v-on.".to_string()
                    },
                    start: v_on_start,
                    end: v_on_end,
                    edits,
                });
                return;
            }
            HandlerKind::Inline => {}
        }
    }
}

struct ProgramRefCollector<'a> {
    refs: &'a mut FxHashSet<String>,
}

impl<'a> Visit<'a> for ProgramRefCollector<'_> {
    fn visit_identifier_reference(&mut self, ident: &oxc_ast::ast::IdentifierReference<'a>) {
        self.refs.insert(ident.name.as_str().to_string());
    }
}

fn extract_identifier_call<'a>(expr: &'a Expression<'a>) -> Option<&'a CallExpression<'a>> {
    if let Expression::CallExpression(call) = unwrap_parens(expr)
        && !call.optional
        && matches!(call.callee, Expression::Identifier(_))
    {
        return Some(call);
    }
    None
}

fn extract_identifier_call_from_stmts<'a>(
    mut body: &'a [Statement<'a>],
) -> Option<&'a CallExpression<'a>> {
    loop {
        let non_empty: Vec<&Statement<'a>> =
            body.iter().filter(|s| !matches!(s, Statement::EmptyStatement(_))).collect();
        if non_empty.len() != 1 {
            return None;
        }
        match non_empty[0] {
            Statement::ExpressionStatement(es) => return extract_identifier_call(&es.expression),
            Statement::BlockStatement(block) => body = &block.body,
            _ => return None,
        }
    }
}

fn params_match_args(
    params: &[oxc_ast::ast::FormalParameter<'_>],
    has_rest: bool,
    call: &CallExpression<'_>,
) -> bool {
    if has_rest || params.len() != call.arguments.len() {
        return false;
    }
    params.iter().zip(call.arguments.iter()).all(|(param, arg)| {
        let BindingPattern::BindingIdentifier(pid) = &param.pattern else {
            return false;
        };
        let Some(Expression::Identifier(aid)) = arg.as_expression() else {
            return false;
        };
        pid.name == aid.name
    })
}

fn has_js_comment(raw: &str) -> bool {
    raw.contains("//") || raw.contains("/*")
}

fn collect_element_vars_flat(element: &Element<'_>, source: &str) -> Vec<String> {
    let mut vars = Vec::new();
    for attr in &element.attributes {
        let Some(val) = attr.value else {
            continue;
        };
        match &attr.kind {
            AttributeKind::Vue(dir) => match dir.name.slice(source) {
                "for" => {
                    if let Some((lhs, _)) = split_v_for_raw(val.span.slice(source)) {
                        extract_v_for_binding_names(lhs, &mut vars);
                    }
                }
                "slot" | "#" => extract_slot_binding_names(val.span.slice(source), &mut vars),
                _ => {}
            },
            AttributeKind::Plain
                if matches!(attr.name.slice(source), "slot-scope" | "scope") =>
            {
                extract_slot_binding_names(val.span.slice(source), &mut vars);
            }
            _ => {}
        }
    }
    vars
}

fn collect_method_param_counts(doc: &SfcDocument<'_>) -> FxHashMap<String, Option<usize>> {
    let mut counts = FxHashMap::default();
    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed =
            Source::from_str(script.content, script_source_type(script.lang), &allocator).parse();
        if script.setup {
            for stmt in &parsed.program.body {
                match stmt {
                    Statement::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            let c = f.params.rest.is_none().then_some(f.params.items.len());
                            counts.insert(id.name.as_str().to_string(), c);
                        }
                    }
                    Statement::VariableDeclaration(v) if v.kind == VariableDeclarationKind::Const => {
                        for d in &v.declarations {
                            if let BindingPattern::BindingIdentifier(id) = &d.id
                                && let Some(init) = &d.init
                            {
                                match unwrap_parens(init) {
                                    Expression::FunctionExpression(f) => {
                                        let c = f.params.rest.is_none().then_some(f.params.items.len());
                                        counts.insert(id.name.as_str().to_string(), c);
                                    }
                                    Expression::ArrowFunctionExpression(a) => {
                                        let c = a.params.rest.is_none().then_some(a.params.items.len());
                                        counts.insert(id.name.as_str().to_string(), c);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else {
            let mut collector = MethodsParamCollector { counts: &mut counts };
            for stmt in &parsed.program.body {
                if let Statement::ExportDefaultDeclaration(exp) = stmt
                    && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &exp.declaration
                {
                    collector.collect_methods(obj);
                }
            }
            collector.visit_program(&parsed.program);
        }
    }
    counts
}

struct MethodsParamCollector<'a> {
    counts: &'a mut FxHashMap<String, Option<usize>>,
}

impl MethodsParamCollector<'_> {
    fn collect_methods(&mut self, obj: &ObjectExpression<'_>) {
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            if property_key_static_name(&p.key) != Some("methods") {
                continue;
            }
            let Expression::ObjectExpression(methods_obj) = unwrap_parens(&p.value) else {
                continue;
            };
            for mp in &methods_obj.properties {
                match mp {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        let Some(name) = property_key_static_name(&p.key) else {
                            continue;
                        };
                        match unwrap_parens(&p.value) {
                            Expression::FunctionExpression(f) => {
                                let c = f.params.rest.is_none().then_some(f.params.items.len());
                                self.counts.insert(name.to_string(), c);
                            }
                            Expression::ArrowFunctionExpression(a) => {
                                let c = a.params.rest.is_none().then_some(a.params.items.len());
                                self.counts.insert(name.to_string(), c);
                            }
                            _ => {}
                        }
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        if let Some(name) = property_key_static_name(&m.key) {
                            let c = m.value.params.rest.is_none().then_some(m.value.params.items.len());
                            self.counts.insert(name.to_string(), c);
                        }
                    }
                    ObjectPropertyKind::SpreadProperty(_) => {}
                }
            }
        }
    }
}

impl<'a> Visit<'a> for MethodsParamCollector<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let is_vue_wrapper = match &call.callee {
            Expression::Identifier(id) => {
                matches!(id.name.as_str(), "defineComponent" | "defineNuxtComponent")
            }
            Expression::StaticMemberExpression(m) => m.property.name == "extend",
            _ => false,
        };
        if is_vue_wrapper && let Some(Argument::ObjectExpression(obj)) = call.arguments.first() {
            self.collect_methods(obj);
        }
        walk::walk_call_expression(self, call);
    }
}

fn decode_numeric_char_refs(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'#'
            && let Some(semi_rel) = input[i + 2..].find(';')
        {
            let body = &input[i + 2..i + 2 + semi_rel];
            let code = if let Some(hex) = body.strip_prefix('x').or_else(|| body.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()
            } else {
                body.parse::<u32>().ok()
            };
            if let Some(ch) = code.and_then(char::from_u32) {
                out.push(ch);
                i += 2 + semi_rel + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().expect("valid UTF-8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
