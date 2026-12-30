//! Cross-block component, directive, slot, ref, variable, and prop-type Vue rules:
//! - `script/no-deprecated-dollar-listeners-api`
//! - `script/no-deprecated-dollar-scopedslots-api`
//! - `script/no-duplicate-attr-inheritance`
//! - `vue/require-component-registration` (`vue/no-undef-components`)
//! - `vue/no-undef-directives`
//! - `vue/no-unused-components`
//! - `vue/no-unused-vars`
//! - `vue/require-explicit-slots`
//! - `script/require-typed-object-prop`
//! - `script/prefer-use-template-ref`
//! - `vue/no-unused-refs`

use std::path::Path;

use cow_utils::CowUtils;
use lazy_regex::regex::Regex;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionBody, AssignmentExpression, AssignmentTarget, BindingPattern,
    CallExpression, Expression, ImportDeclarationSpecifier, ObjectExpression, ObjectPattern,
    ObjectPropertyKind, Program, PropertyKey, Statement, StaticMemberExpression, TSSignature, TSType,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span as HtmlSpan,
    ast::{AttributeKind, Element, Interpolation, NodeId, NodeKind, Quote, Root},
};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType, Span};
use phf::{Set, phf_set};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    casing::{camel_case, capitalize, is_pascal_case, kebab_case, pascal_case},
    expr::{
        collect_referenced_identifiers, extract_slot_binding_names, parse_expression,
        split_v_for_raw, unwrap_parens,
    },
    regex_match::PatternMatcher,
    rules::script_component_rules::collect_vue_objects,
    sfc::{
        SfcDocument, canonical_directive_name, get_directive, get_plain_attr, has_plain_attr,
        has_v_pre,
    },
    tags::{VUE_BUILTIN_COMPONENTS, is_platform_tag},
};

pub const RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API: &str =
    "script/no-deprecated-dollar-listeners-api";
pub const RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API: &str =
    "script/no-deprecated-dollar-scopedslots-api";
pub const RULE_NO_DUPLICATE_ATTR_INHERITANCE: &str = "script/no-duplicate-attr-inheritance";
pub const RULE_NO_UNDEF_COMPONENTS: &str = "vue/require-component-registration";
pub const RULE_NO_UNDEF_DIRECTIVES: &str = "vue/no-undef-directives";
pub const RULE_NO_UNUSED_COMPONENTS: &str = "vue/no-unused-components";
pub const RULE_NO_UNUSED_VARS: &str = "vue/no-unused-vars";
pub const RULE_REQUIRE_EXPLICIT_SLOTS: &str = "script/require-explicit-slots";
pub const RULE_REQUIRE_TYPED_OBJECT_PROP: &str = "script/require-typed-object-prop";
pub const RULE_PREFER_USE_TEMPLATE_REF: &str = "script/prefer-use-template-ref";
pub const RULE_NO_UNUSED_REFS: &str = "vue/no-unused-refs";

static BUILTIN_DIRECTIVES: Set<&'static str> = phf_set! {
    "bind", "cloak", "else", "else-if", "for", "html", "if", "is", "memo", "model", "on", "once",
    "pre", "show", "slot", "text",
};

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct NoDuplicateAttrInheritanceOptions {
    pub check_multi_root_nodes: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoDuplicateAttrInheritance {
    #[serde(default)]
    check_multi_root_nodes: bool,
}

impl NoDuplicateAttrInheritanceOptions {
    /// Parse ESLint positional options for `vue/no-duplicate-attr-inheritance`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoDuplicateAttrInheritance =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { check_multi_root_nodes: parsed.check_multi_root_nodes })
    }
}

#[derive(Debug, Default, Clone)]
pub struct NoUndefComponentsOptions {
    pub ignore_patterns: Vec<Regex>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoUndefComponents {
    #[serde(default)]
    ignore_patterns: Vec<String>,
}

impl NoUndefComponentsOptions {
    /// Parse ESLint positional options for `vue/no-undef-components`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoUndefComponents =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let mut ignore_patterns = Vec::with_capacity(parsed.ignore_patterns.len());
        for pat in parsed.ignore_patterns {
            let re = Regex::new(&pat)
                .map_err(|error| format!("Invalid regex pattern \"{pat}\": {error}"))?;
            ignore_patterns.push(re);
        }
        Ok(Self { ignore_patterns })
    }
}

#[derive(Debug, Default, Clone)]
pub struct NoUndefDirectivesOptions {
    pub ignore: PatternMatcher,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNoUndefDirectives {
    #[serde(default)]
    ignore: Vec<String>,
}

impl NoUndefDirectivesOptions {
    /// Parse ESLint positional options for `vue/no-undef-directives`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoUndefDirectives =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { ignore: PatternMatcher::compile(&parsed.ignore)? })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NoUnusedComponentsOptions {
    pub ignore_when_binding_present: bool,
}

impl Default for NoUnusedComponentsOptions {
    fn default() -> Self {
        Self { ignore_when_binding_present: true }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoUnusedComponents {
    ignore_when_binding_present: Option<bool>,
}

impl NoUnusedComponentsOptions {
    /// Parse ESLint positional options for `vue/no-unused-components`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoUnusedComponents =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { ignore_when_binding_present: parsed.ignore_when_binding_present.unwrap_or(true) })
    }
}

#[derive(Debug, Default, Clone)]
pub struct NoUnusedVarsOptions {
    pub ignore_pattern: Option<Regex>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoUnusedVars {
    ignore_pattern: Option<String>,
}

impl NoUnusedVarsOptions {
    /// Parse ESLint positional options for `vue/no-unused-vars`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoUnusedVars =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let ignore_pattern = match parsed.ignore_pattern {
            Some(pat) => Some(
                Regex::new(&pat)
                    .map_err(|error| format!("Invalid regex pattern \"{pat}\": {error}"))?,
            ),
            None => None,
        };
        Ok(Self { ignore_pattern })
    }
}

#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools)]
pub struct CrossBlockMiscConfig {
    pub no_deprecated_dollar_listeners_api: bool,
    pub no_deprecated_dollar_scopedslots_api: bool,
    pub no_duplicate_attr_inheritance: Option<NoDuplicateAttrInheritanceOptions>,
    pub no_undef_components: Option<NoUndefComponentsOptions>,
    pub no_undef_directives: Option<NoUndefDirectivesOptions>,
    pub no_unused_components: Option<NoUnusedComponentsOptions>,
    pub no_unused_vars: Option<NoUnusedVarsOptions>,
    pub require_explicit_slots: bool,
    pub require_typed_object_prop: bool,
    pub prefer_use_template_ref: bool,
    pub no_unused_refs: bool,
}

impl CrossBlockMiscConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_deprecated_dollar_listeners_api
            || self.no_deprecated_dollar_scopedslots_api
            || self.no_duplicate_attr_inheritance.is_some()
            || self.no_undef_components.is_some()
            || self.no_undef_directives.is_some()
            || self.no_unused_components.is_some()
            || self.no_unused_vars.is_some()
            || self.require_explicit_slots
            || self.require_typed_object_prop
            || self.prefer_use_template_ref
            || self.no_unused_refs
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    filename: &str,
    config: &CrossBlockMiscConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }

    if config.no_deprecated_dollar_listeners_api || config.no_deprecated_dollar_scopedslots_api {
        check_deprecated_dollar_apis_sfc(
            doc,
            config.no_deprecated_dollar_listeners_api,
            config.no_deprecated_dollar_scopedslots_api,
            out,
        );
    }

    if let Some(opts) = config.no_duplicate_attr_inheritance {
        check_no_duplicate_attr_inheritance(doc, opts, out);
    }

    if let Some(opts) = &config.no_undef_components {
        check_no_undef_components(doc, filename, opts, out);
    }

    if let Some(opts) = &config.no_undef_directives {
        check_no_undef_directives(doc, opts, out);
    }

    if let Some(opts) = config.no_unused_components {
        check_no_unused_components(doc, opts, out);
    }

    if let Some(opts) = &config.no_unused_vars {
        check_no_unused_vars(doc, opts, out);
    }

    if config.require_explicit_slots {
        check_require_explicit_slots(doc, out);
    }

    if config.require_typed_object_prop {
        check_require_typed_object_prop_sfc(doc, out);
    }

    if config.prefer_use_template_ref {
        check_prefer_use_template_ref(doc, out);
    }

    if config.no_unused_refs {
        check_no_unused_refs(doc, out);
    }
}

pub fn check_module(
    source: &str,
    filename: &str,
    config: &CrossBlockMiscConfig,
    out: &mut Vec<Finding>,
) {
    if !config.no_deprecated_dollar_listeners_api
        && !config.no_deprecated_dollar_scopedslots_api
        && !config.require_typed_object_prop
    {
        return;
    }

    let allocator = Allocator::default();
    let source_type = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::jsx());
    let parsed = Source::from_str(source, source_type, &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }

    if config.no_deprecated_dollar_listeners_api || config.no_deprecated_dollar_scopedslots_api {
        let is_jsx = Path::new(filename)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));
        for vo in collect_vue_objects(&parsed.program, false, is_jsx) {
            check_dollar_apis_in_obj(
                vo.obj,
                0,
                config.no_deprecated_dollar_listeners_api,
                config.no_deprecated_dollar_scopedslots_api,
                out,
            );
        }
    }

    if config.require_typed_object_prop
        && Path::new(filename).extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("ts")
                || e.eq_ignore_ascii_case("tsx")
                || e.eq_ignore_ascii_case("mts")
                || e.eq_ignore_ascii_case("cts")
        })
    {
        check_typed_object_props_in_program(&parsed.program, 0, false, false, filename, out);
    }
}

// ---------------------------------------------------------------------------
// 1 & 2. `$listeners` & `$scopedSlots`
// ---------------------------------------------------------------------------

fn check_deprecated_dollar_apis_sfc(
    doc: &SfcDocument<'_>,
    check_listeners: bool,
    check_scoped_slots: bool,
    out: &mut Vec<Finding>,
) {
    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        let mut scopes: Vec<FxHashSet<String>> = Vec::new();
        walk_template_for_dollar_apis(
            root,
            tmpl_id,
            doc.source,
            &mut scopes,
            check_listeners,
            check_scoped_slots,
            out,
        );
    }
    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            check_dollar_apis_in_obj(
                vo.obj,
                script.content_span.start,
                check_listeners,
                check_scoped_slots,
                out,
            );
        }
    }
}

fn check_dollar_apis_in_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    check_listeners: bool,
    check_scoped_slots: bool,
    out: &mut Vec<Finding>,
) {
    struct ThisPropVisitor<'a> {
        base: u32,
        check_listeners: bool,
        check_scoped_slots: bool,
        this_aliases: FxHashSet<String>,
        out: &'a mut Vec<Finding>,
    }
    impl<'a> Visit<'a> for ThisPropVisitor<'_> {
        fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
            if let Some(init) = &d.init
                && matches!(unwrap_parens(init), Expression::ThisExpression(_))
                && let BindingPattern::BindingIdentifier(id) = &d.id
            {
                self.this_aliases.insert(id.name.as_str().to_string());
            }
            walk::walk_variable_declarator(self, d);
        }

        fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
            let is_this = match unwrap_parens(&m.object) {
                Expression::ThisExpression(_) => true,
                Expression::Identifier(id) => self.this_aliases.contains(id.name.as_str()),
                _ => false,
            };
            if is_this {
                let ps = m.property.span;
                if self.check_listeners && m.property.name == "$listeners" {
                    self.out.push(Finding {
                        rule: RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API,
                        message: "`$listeners` is deprecated.".to_string(),
                        start: self.base + ps.start,
                        end: self.base + ps.end,
                        edits: Vec::new(),
                    });
                } else if self.check_scoped_slots && m.property.name == "$scopedSlots" {
                    let start = self.base + ps.start;
                    let end = self.base + ps.end;
                    self.out.push(Finding {
                        rule: RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API,
                        message: "`$scopedSlots` is deprecated.".to_string(),
                        start,
                        end,
                        edits: vec![Edit { start, end, text: "$slots".to_string() }],
                    });
                }
            }
            walk::walk_static_member_expression(self, m);
        }
    }
    let mut v = ThisPropVisitor {
        base,
        check_listeners,
        check_scoped_slots,
        this_aliases: FxHashSet::default(),
        out,
    };
    v.visit_object_expression(obj);
}

fn walk_template_for_dollar_apis(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    check_listeners: bool,
    check_scoped_slots: bool,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                check_expr_for_dollar_apis(
                    Interpolation::expression(node.span),
                    source,
                    scopes,
                    check_listeners,
                    check_scoped_slots,
                    out,
                );
            }
            NodeKind::Element(el) => {
                if has_v_pre(el, source) {
                    continue;
                }
                let local = collect_element_declared_var_names(el, source);
                let pushed = !local.is_empty();
                if pushed {
                    scopes.push(local);
                }
                for attr in &el.attributes {
                    if let AttributeKind::Vue(dir) = &attr.kind {
                        if let Some(arg) = dir.argument
                            && arg.dynamic
                        {
                            let raw = arg.span.slice(source);
                            if raw.starts_with('[') && raw.ends_with(']') && raw.len() >= 2 {
                                check_expr_for_dollar_apis(
                                    HtmlSpan::new(arg.span.start + 1, arg.span.end - 1),
                                    source,
                                    scopes,
                                    check_listeners,
                                    check_scoped_slots,
                                    out,
                                );
                            }
                        }
                        if let Some(val) = attr.value {
                            let canon = canonical_directive_name(dir.name.slice(source));
                            if canon == "for" {
                                if let Some((_, rhs)) = split_v_for_raw(val.span.slice(source)) {
                                    let rel =
                                        rhs.as_ptr() as usize - val.span.slice(source).as_ptr() as usize;
                                    check_expr_for_dollar_apis(
                                        HtmlSpan::new(
                                            val.span.start + u32::try_from(rel).unwrap_or(0),
                                            val.span.start
                                                + u32::try_from(rel + rhs.len()).unwrap_or(0),
                                        ),
                                        source,
                                        scopes,
                                        check_listeners,
                                        check_scoped_slots,
                                        out,
                                    );
                                }
                            } else if canon != "slot" {
                                check_expr_for_dollar_apis(
                                    val.span,
                                    source,
                                    scopes,
                                    check_listeners,
                                    check_scoped_slots,
                                    out,
                                );
                            }
                        }
                    }
                }
                walk_template_for_dollar_apis(
                    root,
                    id,
                    source,
                    scopes,
                    check_listeners,
                    check_scoped_slots,
                    out,
                );
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

fn check_expr_for_dollar_apis(
    span: HtmlSpan,
    source: &str,
    scopes: &[FxHashSet<String>],
    check_listeners: bool,
    check_scoped_slots: bool,
    out: &mut Vec<Finding>,
) {
    struct ExprDollarVisitor<'a> {
        base: u32,
        scopes: &'a [FxHashSet<String>],
        local_scopes: Vec<FxHashSet<String>>,
        check_listeners: bool,
        check_scoped_slots: bool,
        out: &'a mut Vec<Finding>,
    }

    impl<'a> Visit<'a> for ExprDollarVisitor<'_> {
        fn visit_function(
            &mut self,
            f: &oxc_ast::ast::Function<'a>,
            flags: oxc_syntax::scope::ScopeFlags,
        ) {
            let mut local = FxHashSet::default();
            for p in &f.params.items {
                collect_binding_names(&p.pattern, &mut local);
            }
            if let Some(rest) = &f.params.rest {
                collect_binding_names(&rest.rest.argument, &mut local);
            }
            self.local_scopes.push(local);
            walk::walk_function(self, f, flags);
            self.local_scopes.pop();
        }

        fn visit_arrow_function_expression(
            &mut self,
            f: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            let mut local = FxHashSet::default();
            for p in &f.params.items {
                collect_binding_names(&p.pattern, &mut local);
            }
            if let Some(rest) = &f.params.rest {
                collect_binding_names(&rest.rest.argument, &mut local);
            }
            self.local_scopes.push(local);
            walk::walk_arrow_function_expression(self, f);
            self.local_scopes.pop();
        }

        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            let name = id.name.as_str();
            if self.scopes.iter().any(|s| s.contains(name))
                || self.local_scopes.iter().any(|s| s.contains(name))
            {
                return;
            }
            if self.check_listeners && name == "$listeners" {
                self.out.push(Finding {
                    rule: RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API,
                    message: "`$listeners` is deprecated.".to_string(),
                    start: self.base + id.span.start,
                    end: self.base + id.span.end,
                    edits: Vec::new(),
                });
            } else if self.check_scoped_slots && name == "$scopedSlots" {
                let start = self.base + id.span.start;
                let end = self.base + id.span.end;
                self.out.push(Finding {
                    rule: RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API,
                    message: "`$scopedSlots` is deprecated.".to_string(),
                    start,
                    end,
                    edits: vec![Edit { start, end, text: "$slots".to_string() }],
                });
            }
        }
    }

    let raw = span.slice(source);
    if !raw.contains("$listeners") && !raw.contains("$scopedSlots") {
        return;
    }
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        let mut v = ExprDollarVisitor {
            base,
            scopes,
            local_scopes: Vec::new(),
            check_listeners,
            check_scoped_slots,
            out,
        };
        v.visit_expression(&expr);
    }
}

// ---------------------------------------------------------------------------
// 3. `script/no-duplicate-attr-inheritance`
// ---------------------------------------------------------------------------

fn check_no_duplicate_attr_inheritance(
    doc: &SfcDocument<'_>,
    opts: NoDuplicateAttrInheritanceOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };

    // Check if `inheritAttrs: false` is set in `<script>` or `defineOptions({ inheritAttrs: false })`.
    let mut should_inherit_attrs = true;
    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            if let Some(val) = find_inherit_attrs_bool(vo.obj) {
                should_inherit_attrs = val;
            }
        }
        if script.setup {
            for stmt in &parsed.program.body {
                if let Statement::ExpressionStatement(es) = stmt
                    && let Expression::CallExpression(call) = unwrap_parens(&es.expression)
                    && matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineOptions")
                    && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
                    && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
                    && let Some(val) = find_inherit_attrs_bool(obj)
                {
                    should_inherit_attrs = val;
                }
            }
        }
    }
    if !should_inherit_attrs {
        return;
    }

    // Check multi-root nodes unless `checkMultiRootNodes: true`.
    let root_elements: Vec<&Element<'_>> = root
        .children(tmpl_id)
        .filter_map(|(_, n)| match &n.kind {
            NodeKind::Element(el) => Some(el.as_ref()),
            _ => None,
        })
        .collect();
    if !opts.check_multi_root_nodes && is_multi_root_elements(&root_elements, doc.source) {
        return;
    }

    let mut scopes = Vec::new();
    walk_for_v_bind_attrs(root, tmpl_id, doc.source, &mut scopes, out);
}

fn find_inherit_attrs_bool(obj: &ObjectExpression<'_>) -> Option<bool> {
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop
            && prop_static_name(&p.key) == Some("inheritAttrs")
        {
            return match unwrap_parens(&p.value) {
                Expression::BooleanLiteral(b) => Some(b.value),
                Expression::NumericLiteral(n) => Some(n.value != 0.0 && !n.value.is_nan()),
                Expression::StringLiteral(s) => Some(!s.value.is_empty()),
                Expression::NullLiteral(_) => Some(false),
                Expression::Identifier(id) if matches!(id.name.as_str(), "undefined" | "NaN") => {
                    Some(false)
                }
                _ => None,
            };
        }
    }
    None
}

fn is_multi_root_elements(elements: &[&Element<'_>], source: &str) -> bool {
    if elements.len() <= 1 {
        return false;
    }
    let is_conditional_group = get_directive(elements[0], source, "if").is_some()
        && (get_directive(elements[elements.len() - 1], source, "else-if").is_some()
            || get_directive(elements[elements.len() - 1], source, "else").is_some())
        && elements[1..elements.len() - 1]
            .iter()
            .all(|el| get_directive(el, source, "else-if").is_some());
    !is_conditional_group
}

fn walk_for_v_bind_attrs(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    out: &mut Vec<Finding>,
) {
    struct AttrsFinder<'a> {
        base: u32,
        scopes: &'a [FxHashSet<String>],
        found: Option<Span>,
    }
    impl<'a> Visit<'a> for AttrsFinder<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if self.found.is_none()
                && id.name == "$attrs"
                && !self.scopes.iter().any(|s| s.contains("$attrs"))
            {
                self.found = Some(Span::new(self.base + id.span.start, self.base + id.span.end));
            }
        }
    }

    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            let local = collect_element_declared_var_names(el, source);
            let pushed = !local.is_empty();
            if pushed {
                scopes.push(local);
            }
            for attr in &el.attributes {
                if let AttributeKind::Vue(dir) = &attr.kind
                    && canonical_directive_name(dir.name.slice(source)) == "bind"
                    && dir.argument.is_none()
                    && let Some(val) = attr.value
                {
                    let raw = val.span.slice(source);
                    if raw.contains("$attrs") {
                        let leading = raw.len() - raw.trim_start().len();
                        let trimmed = raw.trim();
                        let base = val.span.start + u32::try_from(leading).unwrap_or(0);
                        let allocator = Allocator::default();
                        if let Ok(expr) = parse_expression(&allocator, trimmed) {
                            let mut finder = AttrsFinder { base, scopes, found: None };
                            finder.visit_expression(&expr);
                            if let Some(sp) = finder.found {
                                out.push(Finding {
                                    rule: RULE_NO_DUPLICATE_ATTR_INHERITANCE,
                                    message: "Set \"inheritAttrs\" to false.".to_string(),
                                    start: sp.start,
                                    end: sp.end,
                                    edits: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
            walk_for_v_bind_attrs(root, id, source, scopes, out);
            if pushed {
                scopes.pop();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. `vue/require-component-registration` (`vue/no-undef-components`)
// ---------------------------------------------------------------------------

fn check_no_undef_components(
    doc: &SfcDocument<'_>,
    filename: &str,
    opts: &NoUndefComponentsOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };

    let has_script_setup = doc.scripts.iter().any(|s| s.setup);
    let mut setup_names = FxHashSet::default();
    let mut type_only_names = FxHashSet::default();
    let mut option_names = FxHashSet::default();
    let mut option_kebab_names = FxHashSet::default();

    let add_option_name = |name: &str, opts_n: &mut FxHashSet<String>, opts_k: &mut FxHashSet<String>| {
        opts_n.insert(name.to_string());
        opts_k.insert(kebab_case(name));
    };

    if has_script_setup
        && let Some(stem) = Path::new(filename).file_stem().and_then(|s| s.to_str())
    {
        setup_names.insert(stem.to_string());
    }

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        if script.setup {
            collect_top_level_value_and_type_names(
                &parsed.program,
                &mut setup_names,
                &mut type_only_names,
            );
            for stmt in &parsed.program.body {
                if let Statement::ExpressionStatement(es) = stmt
                    && let Expression::CallExpression(call) = unwrap_parens(&es.expression)
                    && matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineOptions")
                    && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
                    && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
                    && let Some(name) = extract_obj_string_prop(obj, "name")
                {
                    add_option_name(name, &mut option_names, &mut option_kebab_names);
                }
            }
        } else {
            for vo in collect_vue_objects(&parsed.program, true, false) {
                for (name, _) in extract_registered_components(vo.obj, script.content_span.start) {
                    add_option_name(&name, &mut option_names, &mut option_kebab_names);
                }
                if let Some(name) = extract_obj_string_prop(vo.obj, "name") {
                    add_option_name(name, &mut option_names, &mut option_kebab_names);
                }
            }
        }
    }

    let is_defined = |raw_name: &str| -> bool {
        if has_script_setup && is_defined_in_setup(raw_name, &setup_names) {
            return true;
        }
        if option_names.contains(raw_name) {
            return true;
        }
        let kebab = kebab_case(raw_name);
        option_kebab_names.contains(&kebab) && !is_pascal_case(raw_name)
    };

    let mut verify = |raw_name: &str, report_span: HtmlSpan| {
        let kebab = kebab_case(raw_name);
        if is_platform_tag(raw_name)
            || VUE_BUILTIN_COMPONENTS.contains(raw_name)
            || VUE_BUILTIN_COMPONENTS.contains(kebab.as_str())
        {
            return;
        }
        let pascal = pascal_case(raw_name);
        if opts
            .ignore_patterns
            .iter()
            .any(|re| re.is_match(raw_name) || re.is_match(&kebab) || re.is_match(&pascal))
        {
            return;
        }
        if is_defined(raw_name) {
            return;
        }
        let message = if has_script_setup && type_only_names.contains(raw_name) {
            format!("The '<{raw_name}>' component has been used, but '{raw_name}' only refers to a type.")
        } else {
            format!("The '<{raw_name}>' component has been used, but not defined.")
        };
        out.push(Finding {
            rule: RULE_NO_UNDEF_COMPONENTS,
            message,
            start: report_span.start,
            end: report_span.end,
            edits: Vec::new(),
        });
    };

    walk_undef_components(root, tmpl_id, doc.source, has_script_setup, &mut verify);
}

fn is_defined_in_setup(raw_name: &str, names: &FxHashSet<String>) -> bool {
    if names.contains(raw_name) {
        return true;
    }
    // Vue's compiler converts hyphenated tags (`my-comp`) to `myComp` / `MyComp`,
    // never underscores (`pascal_case` does NOT resolve to `PascalCase`).
    if !raw_name.contains('_') {
        let camel = camel_case(raw_name);
        let pascal = pascal_case(raw_name);
        if names.contains(&camel) || names.contains(&pascal) {
            return true;
        }
    }
    if let Some((prefix, _)) = raw_name.split_once('.')
        && !prefix.is_empty()
    {
        return is_defined_in_setup(prefix, names);
    }
    false
}

fn walk_undef_components(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    has_script_setup: bool,
    verify: &mut impl FnMut(&str, HtmlSpan),
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            let raw_name = el.name.slice(source);
            verify(raw_name, el.start_tag);

            for attr in &el.attributes {
                match &attr.kind {
                    AttributeKind::Plain if attr.name.slice(source) == "is" => {
                        if let Some(val) = attr.value {
                            let v = val.span.slice(source);
                            let comp = v.strip_prefix("vue:").unwrap_or(v);
                            verify(comp, attr.span());
                        }
                    }
                    AttributeKind::Vue(dir) if !has_script_setup => {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        let is_bind_is = canon == "bind"
                            && dir.argument.is_some_and(|a| !a.dynamic && a.span.slice(source) == "is");
                        if (is_bind_is || canon == "is")
                            && let Some(val) = attr.value
                        {
                            let allocator = Allocator::default();
                            if let Ok(expr) = parse_expression(&allocator, val.span.slice(source))
                                && let Some(comp) = string_literal_value(&expr)
                            {
                                verify(comp, attr.span());
                            }
                        }
                    }
                    _ => {}
                }
            }
            walk_undef_components(root, id, source, has_script_setup, verify);
        }
    }
}

// ---------------------------------------------------------------------------
// 5. `vue/no-undef-directives`
// ---------------------------------------------------------------------------

fn check_no_undef_directives(
    doc: &SfcDocument<'_>,
    opts: &NoUndefDirectivesOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };

    let has_script_setup = doc.scripts.iter().any(|s| s.setup);
    let mut setup_names = FxHashSet::default();
    let mut type_only = FxHashSet::default();
    let mut option_directives = FxHashSet::default();

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        if script.setup {
            collect_top_level_value_and_type_names(&parsed.program, &mut setup_names, &mut type_only);
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            for name in extract_registered_directives(vo.obj) {
                option_directives.insert(name);
            }
        }
    }

    let is_defined = |raw_name: &str| -> bool {
        let camel = camel_case(raw_name);
        if has_script_setup {
            let var_name = format!("v{}", capitalize(&camel));
            if setup_names.contains(&var_name) {
                return true;
            }
        }
        if option_directives.contains(raw_name) {
            return true;
        }
        let target_lower = camel.cow_to_lowercase();
        for name in &option_directives {
            let lower = name.cow_to_lowercase();
            let has_uppercase = name.as_str() != lower.as_ref();
            if has_uppercase && lower.as_ref() == target_lower.as_ref() {
                return true;
            }
        }
        false
    };

    walk_undef_directives(root, tmpl_id, doc.source, opts, &is_defined, out);
}

fn walk_undef_directives(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    opts: &NoUndefDirectivesOptions,
    is_defined: &impl Fn(&str) -> bool,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            for attr in &el.attributes {
                if let AttributeKind::Vue(dir) = &attr.kind {
                    let raw = dir.name.slice(source);
                    let canon = canonical_directive_name(raw);
                    if BUILTIN_DIRECTIVES.contains(canon) {
                        continue;
                    }
                    let raw_custom = raw.strip_prefix("v-").unwrap_or(raw);
                    let kebab = kebab_case(raw_custom);
                    if opts.ignore.is_match(raw_custom) || opts.ignore.is_match(&kebab) {
                        continue;
                    }
                    if !is_defined(raw_custom) {
                        out.push(Finding {
                            rule: RULE_NO_UNDEF_DIRECTIVES,
                            message: format!(
                                "The 'v-{raw_custom}' directive has been used, but not defined."
                            ),
                            start: attr.name.start,
                            end: attr.name.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
            walk_undef_directives(root, id, source, opts, is_defined, out);
        }
    }
}

// ---------------------------------------------------------------------------
// 6. `vue/no-unused-components`
// ---------------------------------------------------------------------------

fn check_no_unused_components(
    doc: &SfcDocument<'_>,
    opts: NoUnusedComponentsOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };
    if let NodeKind::Element(tmpl_el) = &root[tmpl_id].kind
        && has_plain_attr(tmpl_el, doc.source, "src")
    {
        return;
    }

    let mut registered: Vec<(String, Span)> = Vec::new();
    for script in &doc.scripts {
        if script.setup {
            continue;
        }
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            registered = extract_registered_components(vo.obj, script.content_span.start);
        }
    }
    if registered.is_empty() {
        return;
    }

    let mut used = FxHashSet::default();
    let mut ignore_all = false;
    collect_used_components(
        root,
        tmpl_id,
        doc.source,
        opts.ignore_when_binding_present,
        &mut used,
        &mut ignore_all,
    );
    if ignore_all {
        return;
    }

    let mut resolvable = FxHashSet::default();
    for raw in &used {
        resolvable.insert(raw.clone());
        let camel = vue_camelize(raw);
        let pascal = capitalize(&camel);
        resolvable.insert(camel);
        resolvable.insert(pascal);
    }

    for (name, span) in registered {
        if !resolvable.contains(&name) {
            out.push(Finding {
                rule: RULE_NO_UNUSED_COMPONENTS,
                message: format!("The \"{name}\" component has been registered but not used."),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn collect_used_components(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    ignore_when_binding: bool,
    used: &mut FxHashSet<String>,
    ignore_all: &mut bool,
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            let raw = el.name.slice(source);
            if !is_platform_tag(raw) {
                used.insert(raw.to_string());
            }
            for attr in &el.attributes {
                match &attr.kind {
                    AttributeKind::Plain if attr.name.slice(source) == "is" => {
                        if let Some(val) = attr.value {
                            let v = val.span.slice(source);
                            used.insert(v.strip_prefix("vue:").unwrap_or(v).to_string());
                        }
                    }
                    AttributeKind::Vue(dir) => {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        let is_bind_is = canon == "bind"
                            && dir.argument.is_some_and(|a| !a.dynamic && a.span.slice(source) == "is");
                        if (is_bind_is || canon == "is")
                            && let Some(val) = attr.value
                            && !val.span.slice(source).trim().is_empty()
                        {
                            let allocator = Allocator::default();
                            if let Ok(expr) = parse_expression(&allocator, val.span.slice(source)) {
                                if let Some(name) = string_literal_value(&expr) {
                                    used.insert(name.to_string());
                                } else if !matches!(
                                    unwrap_parens(&expr),
                                    Expression::NullLiteral(_)
                                        | Expression::BooleanLiteral(_)
                                        | Expression::NumericLiteral(_)
                                ) && ignore_when_binding
                                {
                                    *ignore_all = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            collect_used_components(root, id, source, ignore_when_binding, used, ignore_all);
        }
    }
}

// ---------------------------------------------------------------------------
// 7. `vue/no-unused-vars`
// ---------------------------------------------------------------------------

struct TemplateVarDecl {
    name: String,
    span: Span,
    is_destructured: bool,
}

fn check_no_unused_vars(
    doc: &SfcDocument<'_>,
    opts: &NoUnusedVarsOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };
    walk_unused_vars(root, tmpl_id, doc.source, opts, out);
}

fn walk_unused_vars(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    opts: &NoUnusedVarsOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            let v_for_vars = extract_v_for_var_decls(el, source);
            let slot_vars = extract_slot_var_decls(el, source);

            if !v_for_vars.is_empty() || !slot_vars.is_empty() {
                let mut used_refs = FxHashSet::default();
                let mut used_tags = FxHashSet::default();
                collect_subtree_refs_and_tags(
                    root,
                    id,
                    el,
                    source,
                    &mut used_refs,
                    &mut used_tags,
                    true,
                );

                check_var_group(&v_for_vars, &used_refs, &used_tags, opts, out);
                check_var_group(&slot_vars, &used_refs, &used_tags, opts, out);
            }

            walk_unused_vars(root, id, source, opts, out);
        }
    }
}

fn check_var_group(
    vars: &[TemplateVarDecl],
    used_refs: &FxHashSet<String>,
    used_tags: &FxHashSet<String>,
    opts: &NoUnusedVarsOptions,
    out: &mut Vec<Finding>,
) {
    let mut has_after_used = false;
    for var in vars.iter().rev() {
        if used_refs.contains(&var.name) {
            has_after_used = true;
            continue;
        }
        if opts.ignore_pattern.as_ref().is_some_and(|re| re.is_match(&var.name))
            || (has_after_used && !var.is_destructured)
            || used_tags.contains(&var.name)
        {
            continue;
        }
        out.push(Finding {
            rule: RULE_NO_UNUSED_VARS,
            message: format!("'{}' is defined but never used.", var.name),
            start: var.span.start,
            end: var.span.end,
            edits: Vec::new(),
        });
    }
}

fn extract_v_for_var_decls(el: &Element<'_>, source: &str) -> Vec<TemplateVarDecl> {
    let mut out = Vec::new();
    for attr in &el.attributes {
        if let AttributeKind::Vue(dir) = &attr.kind
            && canonical_directive_name(dir.name.slice(source)) == "for"
            && let Some(val) = attr.value
        {
            let raw = val.span.slice(source);
            if let Some((lhs, _)) = split_v_for_raw(raw) {
                let lhs_trimmed = lhs.trim();
                let inner = lhs_trimmed
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .unwrap_or(lhs_trimmed);
                let rel = inner.as_ptr() as usize - raw.as_ptr() as usize;
                let base = val.span.start + u32::try_from(rel).unwrap_or(0);
                collect_param_decls(inner, base, &mut out);
            }
        }
    }
    out
}

fn extract_slot_var_decls(el: &Element<'_>, source: &str) -> Vec<TemplateVarDecl> {
    let mut out = Vec::new();
    for attr in &el.attributes {
        let is_slot = match &attr.kind {
            AttributeKind::Vue(dir) => canonical_directive_name(dir.name.slice(source)) == "slot",
            AttributeKind::Plain => matches!(attr.name.slice(source), "slot-scope" | "scope"),
            _ => false,
        };
        if is_slot && let Some(val) = attr.value {
            let raw = val.span.slice(source);
            let trimmed = raw.trim();
            let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
            let base = val.span.start + u32::try_from(rel).unwrap_or(0);
            collect_param_decls(trimmed, base, &mut out);
        }
    }
    out
}

fn collect_param_decls(params: &str, base: u32, out: &mut Vec<TemplateVarDecl>) {
    if params.is_empty() {
        return;
    }
    let wrapped = format!("function _({params}) {{}}");
    let allocator = Allocator::default();
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    if let Some(Statement::FunctionDeclaration(f)) = parsed.program.body.first() {
        for param in &f.params.items {
            collect_binding_pattern_decls(&param.pattern, base, 11, false, out);
        }
    }
}

fn collect_binding_pattern_decls(
    pat: &BindingPattern<'_>,
    base: u32,
    prefix: u32,
    destructured: bool,
    out: &mut Vec<TemplateVarDecl>,
) {
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            out.push(TemplateVarDecl {
                name: id.name.as_str().to_string(),
                span: Span::new(
                    base + id.span.start.saturating_sub(prefix),
                    base + id.span.end.saturating_sub(prefix),
                ),
                is_destructured: destructured,
            });
        }
        BindingPattern::AssignmentPattern(a) => {
            collect_binding_pattern_decls(&a.left, base, prefix, destructured, out);
        }
        BindingPattern::ObjectPattern(op) => {
            for p in &op.properties {
                collect_binding_pattern_decls(&p.value, base, prefix, true, out);
            }
            if let Some(r) = &op.rest {
                collect_binding_pattern_decls(&r.argument, base, prefix, true, out);
            }
        }
        BindingPattern::ArrayPattern(ap) => {
            for el in &ap.elements {
                if let Some(bp) = el.as_binding_pattern() {
                    collect_binding_pattern_decls(bp, base, prefix, true, out);
                }
            }
            if let Some(r) = &ap.rest {
                collect_binding_pattern_decls(&r.argument, base, prefix, true, out);
            }
        }
    }
}

fn collect_subtree_refs_and_tags(
    root: &Root<'_>,
    node_id: NodeId,
    el: &Element<'_>,
    source: &str,
    used_refs: &mut FxHashSet<String>,
    used_tags: &mut FxHashSet<String>,
    is_declaring_el: bool,
) {
    // Collect refs in attributes of this element (skipping v-for LHS & v-slot params on declaring el).
    for attr in &el.attributes {
        if let AttributeKind::Vue(dir) = &attr.kind {
            let canon = canonical_directive_name(dir.name.slice(source));
            if let Some(arg) = dir.argument
                && arg.dynamic
            {
                let raw = arg.span.slice(source);
                if raw.starts_with('[') && raw.ends_with(']') && raw.len() >= 2 {
                    collect_refs_in_js(&raw[1..raw.len() - 1], used_refs);
                }
            }
            if let Some(val) = attr.value {
                let raw = val.span.slice(source);
                if canon == "for" {
                    if let Some((_, rhs)) = split_v_for_raw(raw) {
                        // On the declaring element itself, `v-for="x in items"` RHS is in outer scope,
                        // UNLESS a nested child has `v-for="y in x"`.
                        if !is_declaring_el {
                            collect_refs_in_js(rhs, used_refs);
                        }
                    }
                } else if canon != "slot" {
                    collect_refs_in_js(raw, used_refs);
                }
            }
        }
    }

    for (child_id, child_node) in root.children(node_id) {
        match &child_node.kind {
            NodeKind::Interpolation(_) => {
                collect_refs_in_js(Interpolation::expression(child_node.span).slice(source), used_refs);
            }
            NodeKind::Element(child_el) => {
                if has_v_pre(child_el, source) {
                    continue;
                }
                used_tags.insert(child_el.name.slice(source).to_string());
                let shadowed = collect_element_declared_var_names(child_el, source);
                if shadowed.is_empty() {
                    collect_subtree_refs_and_tags(
                        root, child_id, child_el, source, used_refs, used_tags, false,
                    );
                } else {
                    // Collect child refs, excluding names shadowed by `child_el` (except in `child_el`'s own `v-for` RHS!).
                    for attr in &child_el.attributes {
                        if let AttributeKind::Vue(dir) = &attr.kind
                            && canonical_directive_name(dir.name.slice(source)) == "for"
                            && let Some(val) = attr.value
                            && let Some((_, rhs)) = split_v_for_raw(val.span.slice(source))
                        {
                            collect_refs_in_js(rhs, used_refs);
                        }
                    }
                    let mut inner_refs = FxHashSet::default();
                    let mut inner_tags = FxHashSet::default();
                    collect_subtree_refs_and_tags(
                        root,
                        child_id,
                        child_el,
                        source,
                        &mut inner_refs,
                        &mut inner_tags,
                        true,
                    );
                    for r in inner_refs {
                        if !shadowed.contains(&r) {
                            used_refs.insert(r);
                        }
                    }
                    for t in inner_tags {
                        if !shadowed.contains(&t) {
                            used_tags.insert(t);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_refs_in_js(raw: &str, out: &mut FxHashSet<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    // Strip Vue 2 filter syntax (`expr | filterName`) so filter names are not treated as variable references.
    let expr_part = strip_vue_filters(trimmed);
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, expr_part) {
        for name in collect_referenced_identifiers(&expr) {
            out.insert(name);
        }
        return;
    }
    // Fallback for multi-statement `v-on` handlers.
    let parsed = Source::from_str(trimmed, SourceType::ts(), &allocator).parse();
    if parsed.diagnostics.is_empty() {
        struct StmtRefCollector<'a> {
            out: &'a mut FxHashSet<String>,
        }
        impl<'a> Visit<'a> for StmtRefCollector<'_> {
            fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
                self.out.insert(id.name.as_str().to_string());
            }
        }
        let mut c = StmtRefCollector { out };
        c.visit_program(&parsed.program);
    }
}

fn strip_vue_filters(expr: &str) -> &str {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' | b'`' => quote = Some(b),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'|' if depth == 0 => {
                let prev_pipe = i > 0 && bytes[i - 1] == b'|';
                let next_pipe = i + 1 < bytes.len() && bytes[i + 1] == b'|';
                if !prev_pipe && !next_pipe {
                    return expr[..i].trim_end();
                }
            }
            _ => {}
        }
        i += 1;
    }
    expr
}

// ---------------------------------------------------------------------------
// 8. `vue/require-explicit-slots`
// ---------------------------------------------------------------------------

fn check_require_explicit_slots(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    if !doc.scripts.iter().any(|s| matches!(s.lang, Some("ts" | "tsx"))) {
        return;
    }

    let mut defined_slots: FxHashSet<String> = FxHashSet::default();

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let base = script.content_span.start;
        if script.setup {
            collect_define_slots(&parsed.program, base, &mut defined_slots, out);
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            collect_options_slots_type(vo.obj, base, &mut defined_slots, out);
        }
    }

    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        walk_explicit_slots(root, tmpl_id, doc.source, &defined_slots, out);
    }
}

fn collect_define_slots(
    program: &Program<'_>,
    base: u32,
    defined: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    struct Visitor<'a> {
        program: &'a Program<'a>,
        base: u32,
        defined: &'a mut FxHashSet<String>,
        out: &'a mut Vec<Finding>,
    }
    impl<'a> Visit<'a> for Visitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineSlots")
                && let Some(ta) = &call.type_arguments
                && let Some(first_ty) = ta.params.first()
            {
                collect_slot_ts_type(first_ty, self.program, self.base, self.defined, self.out);
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut v = Visitor { program, base, defined, out };
    v.visit_program(program);
}

fn collect_slot_ts_type(
    ty: &TSType<'_>,
    program: &Program<'_>,
    base: u32,
    defined: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    match ty {
        TSType::TSTypeLiteral(lit) => collect_slot_type_members(&lit.members, base, defined, out),
        TSType::TSTypeReference(tr) => {
            if let oxc_ast::ast::TSTypeName::IdentifierReference(id) = &tr.type_name {
                for stmt in &program.body {
                    match stmt {
                        Statement::TSInterfaceDeclaration(iface) if iface.id.name == id.name => {
                            collect_slot_type_members(&iface.body.body, base, defined, out);
                        }
                        Statement::TSTypeAliasDeclaration(ta) if ta.id.name == id.name => {
                            collect_slot_ts_type(&ta.type_annotation, program, base, defined, out);
                        }
                        Statement::ExportDeclaration(ed) => match &ed.declaration {
                            oxc_ast::ast::Declaration::TSInterfaceDeclaration(iface)
                                if iface.id.name == id.name =>
                            {
                                collect_slot_type_members(&iface.body.body, base, defined, out);
                            }
                            oxc_ast::ast::Declaration::TSTypeAliasDeclaration(ta)
                                if ta.id.name == id.name =>
                            {
                                collect_slot_ts_type(
                                    &ta.type_annotation,
                                    program,
                                    base,
                                    defined,
                                    out,
                                );
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
        }
        TSType::TSIntersectionType(inter) => {
            for t in &inter.types {
                collect_slot_ts_type(t, program, base, defined, out);
            }
        }
        TSType::TSParenthesizedType(p) => {
            collect_slot_ts_type(&p.type_annotation, program, base, defined, out);
        }
        _ => {}
    }
}

fn collect_options_slots_type(
    obj: &ObjectExpression<'_>,
    base: u32,
    defined: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            continue;
        };
        if prop_static_name(&p.key) != Some("slots") {
            continue;
        }
        if let Expression::TSAsExpression(as_expr) = unwrap_parens(&p.value)
            && let TSType::TSTypeReference(tr) = &as_expr.type_annotation
            && let oxc_ast::ast::TSTypeName::IdentifierReference(id) = &tr.type_name
            && id.name == "SlotsType"
            && let Some(ta) = &tr.type_arguments
            && let Some(TSType::TSTypeLiteral(lit)) = ta.params.first()
        {
            collect_slot_type_members(&lit.members, base, defined, out);
        }
    }
}

fn collect_slot_type_members(
    members: &[TSSignature<'_>],
    base: u32,
    defined: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    for member in members {
        let (name, span) = match member {
            TSSignature::TSMethodSignature(ms) => (prop_static_name(&ms.key), ms.span),
            TSSignature::TSPropertySignature(ps) => (prop_static_name(&ps.key), ps.span),
            _ => continue,
        };
        let Some(name) = name else {
            continue;
        };
        if !defined.insert(name.to_string()) {
            out.push(Finding {
                rule: RULE_REQUIRE_EXPLICIT_SLOTS,
                message: format!("Slot {name} is already defined."),
                start: base + span.start,
                end: base + span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn walk_explicit_slots(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    defined: &FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            if el.key == "slot" {
                let mut slot_name: Option<String> = Some("default".to_string());
                let mut dynamic_non_lit = false;
                for attr in &el.attributes {
                    match &attr.kind {
                        AttributeKind::Plain if attr.name.slice(source) == "name" => {
                            slot_name = attr.value.map(|v| v.span.slice(source).to_string());
                            break;
                        }
                        AttributeKind::Vue(dir)
                            if canonical_directive_name(dir.name.slice(source)) == "bind"
                                && dir.argument.is_some_and(|a| !a.dynamic && a.span.slice(source) == "name") =>
                        {
                            if let Some(val) = attr.value {
                                let allocator = Allocator::default();
                                if let Ok(expr) = parse_expression(&allocator, val.span.slice(source))
                                    && let Some(s) = string_literal_value(&expr)
                                {
                                    slot_name = if s.is_empty() { None } else { Some(s.to_string()) };
                                } else {
                                    dynamic_non_lit = true;
                                }
                            } else {
                                dynamic_non_lit = true;
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                if !dynamic_non_lit
                    && !slot_name.as_deref().is_some_and(|n| defined.contains(n))
                {
                    out.push(Finding {
                        rule: RULE_REQUIRE_EXPLICIT_SLOTS,
                        message: "Slots must be explicitly defined.".to_string(),
                        start: node.span.start,
                        end: node.span.end,
                        edits: Vec::new(),
                    });
                }
            }
            walk_explicit_slots(root, id, source, defined, out);
        }
    }
}

// ---------------------------------------------------------------------------
// 9. `script/require-typed-object-prop`
// ---------------------------------------------------------------------------

fn check_require_typed_object_prop_sfc(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    if !doc.scripts.iter().any(|s| matches!(s.lang, Some("ts" | "tsx"))) {
        return;
    }
    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        check_typed_object_props_in_program(
            &parsed.program,
            script.content_span.start,
            true,
            script.setup,
            "component.vue",
            out,
        );
    }
}

fn check_typed_object_props_in_program(
    program: &Program<'_>,
    base: u32,
    is_sfc: bool,
    is_script_setup: bool,
    filename: &str,
    out: &mut Vec<Finding>,
) {
    let is_jsx = Path::new(filename)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));

    if is_script_setup {
        struct SetupDefineProps<'a> {
            base: u32,
            out: &'a mut Vec<Finding>,
        }
        impl<'a> Visit<'a> for SetupDefineProps<'_> {
            fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
                if matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineProps")
                    && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
                    && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
                {
                    check_props_obj_for_untyped_object(obj, self.base, self.out);
                }
                walk::walk_call_expression(self, call);
            }
        }
        let mut v = SetupDefineProps { base, out };
        v.visit_program(program);
    }

    for vo in collect_vue_objects(program, is_sfc, is_jsx) {
        for prop in &vo.obj.properties {
            if let ObjectPropertyKind::ObjectProperty(p) = prop
                && prop_static_name(&p.key) == Some("props")
                && let Expression::ObjectExpression(props_obj) = unwrap_parens(&p.value)
            {
                check_props_obj_for_untyped_object(props_obj, base, out);
            }
        }
    }
}

fn check_props_obj_for_untyped_object(obj: &ObjectExpression<'_>, base: u32, out: &mut Vec<Finding>) {
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            continue;
        };
        check_single_prop_value_for_untyped(&p.value, base, out);
    }
}

fn check_single_prop_value_for_untyped(expr: &Expression<'_>, base: u32, out: &mut Vec<Finding>) {
    match expr {
        Expression::Identifier(id) if matches!(id.name.as_str(), "Object" | "Array") => {
            out.push(Finding {
                rule: RULE_REQUIRE_TYPED_OBJECT_PROP,
                message: "Expected type annotation on object prop.".to_string(),
                start: base + id.span.start,
                end: base + id.span.end,
                edits: Vec::new(),
            });
        }
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                if let Some(Expression::Identifier(id)) = el.as_expression()
                    && matches!(id.name.as_str(), "Object" | "Array")
                {
                    out.push(Finding {
                        rule: RULE_REQUIRE_TYPED_OBJECT_PROP,
                        message: "Expected type annotation on object prop.".to_string(),
                        start: base + id.span.start,
                        end: base + id.span.end,
                        edits: Vec::new(),
                    });
                }
            }
        }
        Expression::ObjectExpression(inner) => {
            for ip in &inner.properties {
                if let ObjectPropertyKind::ObjectProperty(tp) = ip
                    && matches!(&tp.key, PropertyKey::StaticIdentifier(id) if id.name == "type")
                {
                    match &tp.value {
                        Expression::Identifier(id)
                            if matches!(id.name.as_str(), "Object" | "Array") =>
                        {
                            out.push(Finding {
                                rule: RULE_REQUIRE_TYPED_OBJECT_PROP,
                                message: "Expected type annotation on object prop.".to_string(),
                                start: base + id.span.start,
                                end: base + id.span.end,
                                edits: Vec::new(),
                            });
                        }
                        Expression::ArrayExpression(arr) => {
                            for el in &arr.elements {
                                if let Some(Expression::Identifier(id)) = el.as_expression()
                                    && matches!(id.name.as_str(), "Object" | "Array")
                                {
                                    out.push(Finding {
                                        rule: RULE_REQUIRE_TYPED_OBJECT_PROP,
                                        message: "Expected type annotation on object prop."
                                            .to_string(),
                                        start: base + id.span.start,
                                        end: base + id.span.end,
                                        edits: Vec::new(),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 10. `script/prefer-use-template-ref`
// ---------------------------------------------------------------------------

fn check_prefer_use_template_ref(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };

    let mut template_refs: Vec<String> = Vec::new();
    let mut seen_refs = FxHashSet::default();
    collect_template_ref_attrs(root, tmpl_id, doc.source, &mut |name, _| {
        if !name.is_empty() && seen_refs.insert(name.to_string()) {
            template_refs.push(name.to_string());
        }
    });
    if template_refs.is_empty() {
        return;
    }

    let mut script_refs: FxHashMap<String, (String, Span)> = FxHashMap::default();
    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let base = script.content_span.start;
        if script.setup {
            collect_script_ref_decls(&parsed.program.body, base, &mut script_refs);
        } else {
            for vo in collect_vue_objects(&parsed.program, true, false) {
                for prop in &vo.obj.properties {
                    let body = match prop {
                        ObjectPropertyKind::MethodProperty(m)
                            if prop_static_name(&m.key) == Some("setup") =>
                        {
                            m.value.body.as_deref()
                        }
                        ObjectPropertyKind::ObjectProperty(p)
                            if prop_static_name(&p.key) == Some("setup") =>
                        {
                            match unwrap_parens(&p.value) {
                                Expression::FunctionExpression(f) => f.body.as_deref(),
                                Expression::ArrowFunctionExpression(a) => match &a.body {
                                    ArrowFunctionBody::FunctionBody(b) => Some(b.as_ref()),
                                    _ => None,
                                },
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(body) = body {
                        collect_script_ref_decls(&body.statements, base, &mut script_refs);
                    }
                }
            }
        }
    }

    for name in template_refs {
        if let Some((fn_name, span)) = script_refs.get(&name) {
            out.push(Finding {
                rule: RULE_PREFER_USE_TEMPLATE_REF,
                message: format!("Replace '{fn_name}' with 'useTemplateRef'."),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn collect_script_ref_decls(
    stmts: &[Statement<'_>],
    base: u32,
    out: &mut FxHashMap<String, (String, Span)>,
) {
    for stmt in stmts {
        if let Statement::VariableDeclaration(v) = stmt
            && let Some(d) = v.declarations.first()
            && let BindingPattern::BindingIdentifier(id) = &d.id
            && let Some(init) = &d.init
            && let Expression::CallExpression(call) = unwrap_parens(init)
            && let Expression::Identifier(callee) = unwrap_parens(&call.callee)
            && matches!(callee.name.as_str(), "ref" | "shallowRef")
        {
            out.insert(
                id.name.as_str().to_string(),
                (callee.name.as_str().to_string(), Span::new(base + call.span.start, base + call.span.end)),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 11. `vue/no-unused-refs`
// ---------------------------------------------------------------------------

fn check_no_unused_refs(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(tmpl) = &doc.template else {
        return;
    };
    let Some(tmpl_id) = tmpl.node_id else {
        return;
    };

    let mut define_refs: Vec<(String, Span)> = Vec::new();
    collect_template_ref_attrs(root, tmpl_id, doc.source, &mut |name, val_span| {
        define_refs.push((name.to_string(), Span::new(val_span.start, val_span.end)));
    });
    if define_refs.is_empty() {
        return;
    }

    let mut used_refs: FxHashSet<String> = FxHashSet::default();
    let mut has_unknown = false;

    // Collect template `$refs` usages.
    let mut scopes = Vec::new();
    walk_template_for_refs(root, tmpl_id, doc.source, &mut scopes, &mut used_refs, &mut has_unknown);
    if has_unknown {
        return;
    }

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        if script.setup {
            let mut dummy_types = FxHashSet::default();
            collect_top_level_value_and_type_names(&parsed.program, &mut used_refs, &mut dummy_types);
        }
        for vo in collect_vue_objects(&parsed.program, true, false) {
            collect_setup_returned_keys(vo.obj, &mut used_refs);
        }
        collect_script_refs_usages(&parsed.program, &mut used_refs, &mut has_unknown);
        if has_unknown {
            return;
        }
    }

    for (name, span) in define_refs {
        if !used_refs.contains(&name) {
            out.push(Finding {
                rule: RULE_NO_UNUSED_REFS,
                message: format!("'{name}' is defined as ref, but never used."),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn collect_template_ref_attrs(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    on_ref: &mut impl FnMut(&str, HtmlSpan),
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            if let Some(attr) = get_plain_attr(el, source, "ref")
                && let Some(val) = attr.value
            {
                let q = u32::from(val.quote != Quote::None);
                let full_val = HtmlSpan::new(val.span.start.saturating_sub(q), val.span.end + q);
                on_ref(val.span.slice(source), full_val);
            }
            collect_template_ref_attrs(root, id, source, on_ref);
        }
    }
}

fn walk_template_for_refs(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    used_refs: &mut FxHashSet<String>,
    has_unknown: &mut bool,
) {
    if *has_unknown {
        return;
    }
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                inspect_template_expr_for_refs(
                    Interpolation::expression(node.span).slice(source),
                    scopes,
                    used_refs,
                    has_unknown,
                );
            }
            NodeKind::Element(el) => {
                if has_v_pre(el, source) {
                    continue;
                }
                let local = collect_element_declared_var_names(el, source);
                let pushed = !local.is_empty();
                if pushed {
                    scopes.push(local);
                }
                for attr in &el.attributes {
                    if let AttributeKind::Vue(dir) = &attr.kind
                        && let Some(val) = attr.value
                    {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        if canon != "slot" {
                            inspect_template_expr_for_refs(
                                val.span.slice(source),
                                scopes,
                                used_refs,
                                has_unknown,
                            );
                        }
                    }
                }
                walk_template_for_refs(root, id, source, scopes, used_refs, has_unknown);
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

fn inspect_template_expr_for_refs(
    raw: &str,
    scopes: &[FxHashSet<String>],
    used_refs: &mut FxHashSet<String>,
    has_unknown: &mut bool,
) {
    if !raw.contains("$refs") || scopes.iter().any(|s| s.contains("$refs")) {
        return;
    }
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, raw.trim()) {
        let mut visitor = RefsUsageVisitor {
            use_template_ref_names: FxHashSet::default(),
            vue_ns_names: FxHashSet::default(),
            shadowed_scopes: Vec::new(),
            used_refs,
            has_unknown,
            handled_spans: FxHashSet::default(),
        };
        visitor.visit_expression(&expr);
    }
}

fn collect_script_refs_usages(
    program: &Program<'_>,
    used_refs: &mut FxHashSet<String>,
    has_unknown: &mut bool,
) {
    let mut use_template_ref_names = FxHashSet::default();
    let mut vue_ns_names = FxHashSet::default();
    let mut imported_non_vue = FxHashSet::default();
    for stmt in &program.body {
        if let Statement::ImportDeclaration(imp) = stmt
            && !imp.import_kind.is_type()
            && let Some(specs) = &imp.specifiers
        {
            let is_vue = imp.source.value == "vue";
            for spec in specs {
                match spec {
                    ImportDeclarationSpecifier::ImportSpecifier(s)
                        if !s.import_kind.is_type() && s.imported.name() == "useTemplateRef" =>
                    {
                        if is_vue {
                            use_template_ref_names.insert(s.local.name.as_str().to_string());
                        } else {
                            imported_non_vue.insert(s.local.name.as_str().to_string());
                        }
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) if is_vue => {
                        vue_ns_names.insert(ns.local.name.as_str().to_string());
                    }
                    _ => {}
                }
            }
        }
    }
    // Track top-level aliases: `const tr = useTemplateRef` or `const tr = Vue.useTemplateRef`.
    for stmt in &program.body {
        if let Statement::VariableDeclaration(v) = stmt {
            for d in &v.declarations {
                if let BindingPattern::BindingIdentifier(id) = &d.id
                    && let Some(init) = &d.init
                {
                    let is_alias = match unwrap_parens(init) {
                        Expression::Identifier(r) => {
                            use_template_ref_names.contains(r.name.as_str())
                        }
                        Expression::StaticMemberExpression(m) => {
                            m.property.name == "useTemplateRef"
                                && matches!(unwrap_parens(&m.object), Expression::Identifier(ns) if vue_ns_names.contains(ns.name.as_str()))
                        }
                        _ => false,
                    };
                    if is_alias {
                        use_template_ref_names.insert(id.name.as_str().to_string());
                    }
                }
            }
        }
    }
    if !imported_non_vue.contains("useTemplateRef") {
        use_template_ref_names.insert("useTemplateRef".to_string());
    }

    let mut visitor = RefsUsageVisitor {
        use_template_ref_names,
        vue_ns_names,
        shadowed_scopes: Vec::new(),
        used_refs,
        has_unknown,
        handled_spans: FxHashSet::default(),
    };
    visitor.visit_program(program);
}

struct RefsUsageVisitor<'a> {
    use_template_ref_names: FxHashSet<String>,
    vue_ns_names: FxHashSet<String>,
    shadowed_scopes: Vec<FxHashSet<String>>,
    used_refs: &'a mut FxHashSet<String>,
    has_unknown: &'a mut bool,
    handled_spans: FxHashSet<Span>,
}

impl RefsUsageVisitor<'_> {
    fn is_shadowed(&self, name: &str) -> bool {
        self.shadowed_scopes.iter().any(|s| s.contains(name))
    }

    fn extract_obj_assign_target(&mut self, op: &oxc_ast::ast::ObjectAssignmentTarget<'_>) {
        if op.rest.is_some() {
            *self.has_unknown = true;
            return;
        }
        for prop in &op.properties {
            match prop {
                oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(id) => {
                    self.used_refs.insert(id.binding.name.as_str().to_string());
                }
                oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                    if let Some(name) = prop_static_name(&p.name) {
                        self.used_refs.insert(name.to_string());
                    } else {
                        *self.has_unknown = true;
                        return;
                    }
                }
            }
        }
    }
    fn is_refs_expr(expr: &Expression<'_>) -> bool {
        let unwrapped = match unwrap_parens(expr) {
            Expression::ChainExpression(c) => match &c.expression {
                oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                    return m.property.name == "$refs";
                }
                _ => return false,
            },
            other => other,
        };
        match unwrapped {
            Expression::Identifier(id) => id.name == "$refs",
            Expression::StaticMemberExpression(m) => m.property.name == "$refs",
            _ => false,
        }
    }

    fn extract_object_pattern(&mut self, op: &ObjectPattern<'_>) {
        if op.rest.is_some() {
            *self.has_unknown = true;
            return;
        }
        for prop in &op.properties {
            if let Some(name) = prop_static_name(&prop.key) {
                self.used_refs.insert(name.to_string());
            } else {
                *self.has_unknown = true;
                return;
            }
        }
    }
}

impl<'a> Visit<'a> for RefsUsageVisitor<'_> {
    fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
        if Self::is_refs_expr(&m.object) {
            self.used_refs.insert(m.property.name.as_str().to_string());
            self.handled_spans.insert(unwrap_parens(&m.object).span());
            return;
        }
        walk::walk_static_member_expression(self, m);
    }

    fn visit_computed_member_expression(
        &mut self,
        m: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        if Self::is_refs_expr(&m.object) {
            if let Some(name) = string_literal_value(&m.expression) {
                self.used_refs.insert(name.to_string());
            } else {
                *self.has_unknown = true;
            }
            self.handled_spans.insert(unwrap_parens(&m.object).span());
            return;
        }
        walk::walk_computed_member_expression(self, m);
    }

    fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
        if let Some(init) = &d.init {
            if Self::is_refs_expr(init) {
                self.handled_spans.insert(unwrap_parens(init).span());
                match &d.id {
                    BindingPattern::ObjectPattern(op) => self.extract_object_pattern(op),
                    BindingPattern::BindingIdentifier(_) => *self.has_unknown = true,
                    _ => {}
                }
                return;
            }
            if let BindingPattern::ObjectPattern(op) = &d.id {
                for prop in &op.properties {
                    if prop_static_name(&prop.key) == Some("$refs") {
                        match &prop.value {
                            BindingPattern::ObjectPattern(inner) => self.extract_object_pattern(inner),
                            _ if !prop.shorthand => *self.has_unknown = true,
                            _ => {}
                        }
                    }
                }
            }
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_function(
        &mut self,
        f: &oxc_ast::ast::Function<'a>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        let mut local = FxHashSet::default();
        for p in &f.params.items {
            collect_binding_names(&p.pattern, &mut local);
        }
        if let Some(body) = &f.body {
            for stmt in &body.statements {
                if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        collect_binding_names(&d.id, &mut local);
                    }
                }
            }
        }
        self.shadowed_scopes.push(local);
        walk::walk_function(self, f, flags);
        self.shadowed_scopes.pop();
    }

    fn visit_arrow_function_expression(&mut self, f: &oxc_ast::ast::ArrowFunctionExpression<'a>) {
        let mut local = FxHashSet::default();
        for p in &f.params.items {
            collect_binding_names(&p.pattern, &mut local);
        }
        if let ArrowFunctionBody::FunctionBody(body) = &f.body {
            for stmt in &body.statements {
                if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        collect_binding_names(&d.id, &mut local);
                    }
                }
            }
        }
        self.shadowed_scopes.push(local);
        walk::walk_arrow_function_expression(self, f);
        self.shadowed_scopes.pop();
    }

    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        if Self::is_refs_expr(&expr.right) {
            self.handled_spans.insert(unwrap_parens(&expr.right).span());
            match &expr.left {
                AssignmentTarget::ObjectAssignmentTarget(op) => self.extract_obj_assign_target(op),
                AssignmentTarget::AssignmentTargetIdentifier(_) => *self.has_unknown = true,
                _ => {}
            }
            return;
        }
        // `({ $refs: { b } } = this)`
        if let AssignmentTarget::ObjectAssignmentTarget(op) = &expr.left {
            for prop in &op.properties {
                if let oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) =
                    prop
                    && prop_static_name(&p.name) == Some("$refs")
                {
                    match &p.binding {
                        oxc_ast::ast::AssignmentTargetMaybeDefault::ObjectAssignmentTarget(
                            inner,
                        ) => self.extract_obj_assign_target(inner),
                        _ => *self.has_unknown = true,
                    }
                }
            }
        }
        walk::walk_assignment_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let is_use_template_ref = match unwrap_parens(&call.callee) {
            Expression::Identifier(id) => {
                !self.is_shadowed(id.name.as_str())
                    && self.use_template_ref_names.contains(id.name.as_str())
            }
            Expression::StaticMemberExpression(m) => {
                m.property.name == "useTemplateRef"
                    && matches!(unwrap_parens(&m.object), Expression::Identifier(ns) if !self.is_shadowed(ns.name.as_str()) && self.vue_ns_names.contains(ns.name.as_str()))
            }
            _ => false,
        };
        if is_use_template_ref
            && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
            && let Some(name) = string_literal_value(arg)
        {
            self.used_refs.insert(name.to_string());
        }
        for arg in &call.arguments {
            if let Some(e) = arg.as_expression()
                && Self::is_refs_expr(e)
            {
                *self.has_unknown = true;
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_return_statement(&mut self, ret: &oxc_ast::ast::ReturnStatement<'a>) {
        if let Some(arg) = &ret.argument
            && Self::is_refs_expr(arg)
        {
            *self.has_unknown = true;
        }
        walk::walk_return_statement(self, ret);
    }

    fn visit_for_in_statement(&mut self, stmt: &oxc_ast::ast::ForInStatement<'a>) {
        if Self::is_refs_expr(&stmt.right) {
            *self.has_unknown = true;
        }
        walk::walk_for_in_statement(self, stmt);
    }
}

fn collect_setup_returned_keys(obj: &ObjectExpression<'_>, out: &mut FxHashSet<String>) {
    for prop in &obj.properties {
        let setup_body = match prop {
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("setup") => {
                (m.value.body.as_deref(), None)
            }
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("setup") => {
                match unwrap_parens(&p.value) {
                    Expression::FunctionExpression(f) => (f.body.as_deref(), None),
                    Expression::ArrowFunctionExpression(a) => match &a.body {
                        ArrowFunctionBody::FunctionBody(b) => (Some(b.as_ref()), None),
                        _ => (None, a.get_expression()),
                    },
                    _ => continue,
                }
            }
            _ => continue,
        };
        if let Some(expr) = setup_body.1
            && let Expression::ObjectExpression(ret_obj) = unwrap_parens(expr)
        {
            for p in &ret_obj.properties {
                if let ObjectPropertyKind::ObjectProperty(op) = p
                    && let Some(n) = prop_static_name(&op.key)
                {
                    out.insert(n.to_string());
                }
            }
        }
        if let Some(body) = setup_body.0 {
            for stmt in &body.statements {
                if let Statement::ReturnStatement(ret) = stmt
                    && let Some(arg) = &ret.argument
                    && let Expression::ObjectExpression(ret_obj) = unwrap_parens(arg)
                {
                    for p in &ret_obj.properties {
                        match p {
                            ObjectPropertyKind::ObjectProperty(op) => {
                                if let Some(n) = prop_static_name(&op.key) {
                                    out.insert(n.to_string());
                                }
                            }
                            ObjectPropertyKind::MethodProperty(mp) => {
                                if let Some(n) = prop_static_name(&mp.key) {
                                    out.insert(n.to_string());
                                }
                            }
                            ObjectPropertyKind::SpreadProperty(_) => {}
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn collect_element_declared_var_names(el: &Element<'_>, source: &str) -> FxHashSet<String> {
    let mut buf = Vec::new();
    for attr in &el.attributes {
        match &attr.kind {
            AttributeKind::Vue(dir) => {
                let canon = canonical_directive_name(dir.name.slice(source));
                if let Some(val) = attr.value {
                    if canon == "for" {
                        if let Some((lhs, _)) = split_v_for_raw(val.span.slice(source)) {
                            let inner = lhs
                                .trim()
                                .strip_prefix('(')
                                .and_then(|s| s.strip_suffix(')'))
                                .unwrap_or(lhs.trim());
                            extract_slot_binding_names(inner, &mut buf);
                        }
                    } else if canon == "slot" {
                        extract_slot_binding_names(val.span.slice(source), &mut buf);
                    }
                }
            }
            AttributeKind::Plain
                if matches!(attr.name.slice(source), "slot-scope" | "scope") =>
            {
                if let Some(val) = attr.value {
                    extract_slot_binding_names(val.span.slice(source), &mut buf);
                }
            }
            _ => {}
        }
    }
    buf.into_iter().collect()
}

fn collect_top_level_value_and_type_names(
    program: &Program<'_>,
    values: &mut FxHashSet<String>,
    types: &mut FxHashSet<String>,
) {
    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(imp) => {
                let Some(specs) = &imp.specifiers else {
                    continue;
                };
                for spec in specs {
                    match spec {
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                            if imp.import_kind.is_type() {
                                types.insert(s.local.name.as_str().to_string());
                            } else {
                                values.insert(s.local.name.as_str().to_string());
                            }
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                            if imp.import_kind.is_type() {
                                types.insert(s.local.name.as_str().to_string());
                            } else {
                                values.insert(s.local.name.as_str().to_string());
                            }
                        }
                        ImportDeclarationSpecifier::ImportSpecifier(s) => {
                            if imp.import_kind.is_type() || s.import_kind.is_type() {
                                types.insert(s.local.name.as_str().to_string());
                            } else {
                                values.insert(s.local.name.as_str().to_string());
                            }
                        }
                    }
                }
            }
            Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    collect_binding_names(&d.id, values);
                }
            }
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    values.insert(id.name.as_str().to_string());
                }
            }
            Statement::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    values.insert(id.name.as_str().to_string());
                }
            }
            Statement::TSEnumDeclaration(e) => {
                values.insert(e.id.name.as_str().to_string());
            }
            Statement::TSTypeAliasDeclaration(t) => {
                types.insert(t.id.name.as_str().to_string());
            }
            Statement::TSInterfaceDeclaration(i) => {
                types.insert(i.id.name.as_str().to_string());
            }
            _ => {}
        }
    }
}

fn collect_binding_names(pat: &BindingPattern<'_>, out: &mut FxHashSet<String>) {
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            out.insert(id.name.as_str().to_string());
        }
        BindingPattern::AssignmentPattern(a) => collect_binding_names(&a.left, out),
        BindingPattern::ObjectPattern(op) => {
            for p in &op.properties {
                collect_binding_names(&p.value, out);
            }
            if let Some(r) = &op.rest {
                collect_binding_names(&r.argument, out);
            }
        }
        BindingPattern::ArrayPattern(ap) => {
            for el in &ap.elements {
                if let Some(bp) = el.as_binding_pattern() {
                    collect_binding_names(bp, out);
                }
            }
            if let Some(r) = &ap.rest {
                collect_binding_names(&r.argument, out);
            }
        }
    }
}

/// Vue's runtime `camelize` (`str.replace(/-(\w)/g, (_, c) => c.toUpperCase())`):
/// preserves the first character's case so `MyCoolComponent` does not match `myCoolComponent`,
/// while `the-button` / `The-button` / `the-Button` all camelize to `theButton` -> `TheButton`.
fn vue_camelize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-'
            && let Some(&next) = chars.peek()
            && (next.is_ascii_alphanumeric() || next == '_')
        {
            chars.next();
            out.push(next.to_ascii_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn extract_registered_components(obj: &ObjectExpression<'_>, base: u32) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            continue;
        };
        if prop_static_name(&p.key) != Some("components") {
            continue;
        }
        if let Expression::ObjectExpression(comps) = unwrap_parens(&p.value) {
            for cp in &comps.properties {
                if let ObjectPropertyKind::ObjectProperty(comp_prop) = cp
                    && let Some(name) = prop_static_name_or_computed(&comp_prop.key)
                {
                    out.push((
                        name.to_string(),
                        Span::new(base + comp_prop.span.start, base + comp_prop.span.end),
                    ));
                }
            }
        }
    }
    out
}

fn prop_static_name_or_computed<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    if let Some(n) = prop_static_name(key) {
        return Some(n);
    }
    match key {
        PropertyKey::StringLiteral(s) => s.value.as_str(),
        PropertyKey::TemplateLiteral(t) if t.expressions.is_empty() => {
            t.quasis.first().and_then(|q| q.value.cooked.as_ref().and_then(|c| c.as_str()))
        }
        _ => None,
    }
}

fn extract_registered_directives(obj: &ObjectExpression<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            continue;
        };
        if prop_static_name(&p.key) != Some("directives") {
            continue;
        }
        if let Expression::ObjectExpression(dirs) = unwrap_parens(&p.value) {
            for dp in &dirs.properties {
                if let ObjectPropertyKind::ObjectProperty(dir_prop) = dp
                    && let Some(name) = prop_static_name(&dir_prop.key)
                {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

fn extract_obj_string_prop<'a>(obj: &'a ObjectExpression<'a>, key: &str) -> Option<&'a str> {
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop
            && prop_static_name(&p.key) == Some(key)
        {
            return string_literal_value(&p.value);
        }
    }
    None
}

fn prop_static_name<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StaticStringLiteral(lit) => lit.value.as_str(),
        _ => None,
    }
}

fn string_literal_value<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    match unwrap_parens(expr) {
        Expression::StringLiteral(s) => s.value.as_str(),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
            t.quasis.first().and_then(|q| q.value.cooked.as_ref().and_then(|c| c.as_str()))
        }
        _ => None,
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
