//! Deep semantic cross-block property & reactivity Vue rules:
//! - `vue/no-mutating-props`
//! - `vue/no-undef-properties`
//! - `vue/no-unused-properties`
//! - `script/no-use-computed-property-like-method`

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionBody, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget,
    BindingPattern, CallExpression, Expression, Function, ImportDeclarationSpecifier,
    ObjectExpression, ObjectPropertyKind, Program, PropertyKey, ReturnStatement, Statement,
    StaticMemberExpression, TSSignature, TSType, UnaryExpression, UnaryOperator, UpdateExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span as HtmlSpan,
    ast::{AttributeKind, Element, Interpolation, NodeId, NodeKind, Root},
};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType, Span};
use phf::{Set, phf_set};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Finding,
    expr::{
        collect_referenced_identifiers, extract_slot_binding_names, parse_expression,
        split_v_for_raw, unwrap_parens,
    },
    regex_match::PatternMatcher,
    rules::script_component_rules::collect_vue_objects,
    sfc::{SfcDocument, canonical_directive_name, get_plain_attr, has_v_pre},
};

pub const RULE_NO_MUTATING_PROPS: &str = "vue/no-mutating-props";
pub const RULE_NO_UNDEF_PROPERTIES: &str = "vue/no-undef-properties";
pub const RULE_NO_UNUSED_PROPERTIES: &str = "vue/no-unused-properties";
pub const RULE_NO_USE_COMPUTED_LIKE_METHOD: &str = "script/no-use-computed-property-like-method";

static VUE_RESERVED_PROPS: Set<&'static str> = phf_set! {
    "$data", "$props", "$el", "$options", "$parent", "$root", "$children", "$slots",
    "$scopedSlots", "$refs", "$isServer", "$attrs", "$listeners", "$watch", "$set", "$delete",
    "$on", "$once", "$off", "$emit", "$mount", "$forceUpdate", "$nextTick", "$destroy", "$event",
};

static JS_GLOBALS_WHITELIST: Set<&'static str> = phf_set! {
    "Infinity", "undefined", "NaN", "isFinite", "isNaN", "parseFloat", "parseInt", "decodeURI",
    "decodeURIComponent", "encodeURI", "encodeURIComponent", "Math", "Number", "Date", "Array",
    "Object", "Boolean", "String", "RegExp", "Map", "Set", "JSON", "Intl", "BigInt", "console",
    "window", "document", "Symbol", "Promise", "Error", "TypeError", "RangeError", "URL",
    "URLSearchParams", "WeakMap", "WeakSet", "Reflect", "Proxy",
    "globalThis", "true", "false", "null",
};

static MUTATING_ARRAY_METHODS: Set<&'static str> = phf_set! {
    "copyWithin", "fill", "pop", "push", "reverse", "shift", "sort", "splice", "unshift",
};

static NATIVE_NON_FN_PROP_TYPES: Set<&'static str> = phf_set! {
    "String", "Number", "BigInt", "Boolean", "Object", "Array", "Symbol",
};

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct NoMutatingPropsOptions {
    pub shallow_only: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoMutatingProps {
    #[serde(default)]
    shallow_only: bool,
}

impl NoMutatingPropsOptions {
    /// Parse ESLint positional options for `vue/no-mutating-props`.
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
        let parsed: RawNoMutatingProps =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { shallow_only: parsed.shallow_only })
    }
}

#[derive(Debug, Clone)]
pub struct NoUndefPropertiesOptions {
    pub ignores: PatternMatcher,
}

impl Default for NoUndefPropertiesOptions {
    fn default() -> Self {
        Self {
            ignores: PatternMatcher::compile(&["/^\\$/".to_string()])
                .expect("default regex is valid"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNoUndefProperties {
    ignores: Option<Vec<String>>,
}

impl NoUndefPropertiesOptions {
    /// Parse ESLint positional options for `vue/no-undef-properties`.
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
        let parsed: RawNoUndefProperties =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        match parsed.ignores {
            Some(list) => Ok(Self { ignores: PatternMatcher::compile(&list)? }),
            None => Ok(Self::default()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NoUnusedPropertiesOptions {
    pub groups: FxHashSet<String>,
    pub deep_data: bool,
    pub ignore_public_members: bool,
    pub unknown_member_as_unreferenced: bool,
    pub return_as_unreferenced: bool,
}

impl Default for NoUnusedPropertiesOptions {
    fn default() -> Self {
        Self {
            groups: std::iter::once("props".to_string()).collect(),
            deep_data: false,
            ignore_public_members: false,
            unknown_member_as_unreferenced: false,
            return_as_unreferenced: false,
        }
    }
}

static VALID_UNUSED_PROP_GROUPS: Set<&'static str> = phf_set! {
    "props", "data", "asyncData", "computed", "methods", "setup", "inject",
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoUnusedProperties {
    groups: Option<Vec<String>>,
    #[serde(default)]
    deep_data: bool,
    #[serde(default)]
    ignore_public_members: bool,
    #[serde(default)]
    unreferenced_options: Vec<String>,
}

impl NoUnusedPropertiesOptions {
    /// Parse ESLint positional options for `vue/no-unused-properties`.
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
        let parsed: RawNoUnusedProperties =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let groups = if let Some(gs) = parsed.groups {
            let mut set = FxHashSet::default();
            for g in gs {
                if !VALID_UNUSED_PROP_GROUPS.contains(g.as_str()) {
                    return Err(format!("Unknown group '{g}'."));
                }
                if !set.insert(g.clone()) {
                    return Err(format!("Duplicate group '{g}'."));
                }
            }
            set
        } else {
            std::iter::once("props".to_string()).collect()
        };
        let mut unknown_member_as_unreferenced = false;
        let mut return_as_unreferenced = false;
        for u in parsed.unreferenced_options {
            match u.as_str() {
                "unknownMemberAsUnreferenced" => unknown_member_as_unreferenced = true,
                "returnAsUnreferenced" => return_as_unreferenced = true,
                _ => return Err(format!("Unknown unreferencedOption '{u}'.")),
            }
        }
        Ok(Self {
            groups,
            deep_data: parsed.deep_data,
            ignore_public_members: parsed.ignore_public_members,
            unknown_member_as_unreferenced,
            return_as_unreferenced,
        })
    }
}

#[derive(Debug, Default)]
#[expect(clippy::struct_field_names)]
pub struct CrossBlockPropertyConfig {
    pub no_mutating_props: Option<NoMutatingPropsOptions>,
    pub no_undef_properties: Option<NoUndefPropertiesOptions>,
    pub no_unused_properties: Option<NoUnusedPropertiesOptions>,
    pub no_use_computed_like_method: bool,
}

impl CrossBlockPropertyConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_mutating_props.is_some()
            || self.no_undef_properties.is_some()
            || self.no_unused_properties.is_some()
            || self.no_use_computed_like_method
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    _filename: &str,
    config: &CrossBlockPropertyConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }
    if let Some(opts) = config.no_mutating_props {
        check_no_mutating_props_sfc(doc, opts, out);
    }
    if let Some(opts) = &config.no_undef_properties {
        check_no_undef_properties_sfc(doc, opts, out);
    }
    if let Some(opts) = &config.no_unused_properties {
        check_no_unused_properties_sfc(doc, opts, out);
    }
    if config.no_use_computed_like_method {
        check_no_use_computed_like_method_sfc(doc, out);
    }
}

pub fn check_module(
    source: &str,
    filename: &str,
    config: &CrossBlockPropertyConfig,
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
    let is_jsx = Path::new(filename)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));

    if let Some(opts) = config.no_mutating_props {
        for vo in collect_vue_objects(&parsed.program, false, is_jsx) {
            check_mutating_props_in_vue_obj(vo.obj, 0, opts, out);
        }
    }
    if let Some(opts) = &config.no_undef_properties {
        for vo in collect_vue_objects(&parsed.program, false, is_jsx) {
            check_undef_properties_in_vue_obj(vo.obj, 0, opts, None, out);
        }
    }
    if let Some(opts) = &config.no_unused_properties {
        for vo in collect_vue_objects(&parsed.program, false, is_jsx) {
            check_unused_properties_in_vue_obj(
                vo.obj,
                source,
                0,
                opts,
                &FxHashSet::default(),
                &FxHashSet::default(),
                &FxHashMap::default(),
                &FxHashSet::default(),
                false,
                out,
            );
        }
    }
    if config.no_use_computed_like_method {
        for vo in collect_vue_objects(&parsed.program, false, is_jsx) {
            check_computed_like_method_in_obj(vo.obj, 0, None, out);
        }
    }
}

// ---------------------------------------------------------------------------
// 1. `vue/no-mutating-props`
// ---------------------------------------------------------------------------

struct MutatingPropsInfo {
    /// Root props variable name in `<script setup>` (`const props = defineProps(...)`).
    props_obj_name: Option<String>,
    /// Declared prop names.
    prop_names: FxHashSet<String>,
}

fn check_no_mutating_props_sfc(
    doc: &SfcDocument<'_>,
    opts: NoMutatingPropsOptions,
    out: &mut Vec<Finding>,
) {
    let mut tmpl_props: Option<MutatingPropsInfo> = None;

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let base = script.content_span.start;
        if script.setup {
            let mut info =
                MutatingPropsInfo { props_obj_name: None, prop_names: FxHashSet::default() };
            let mut destructured_props: FxHashMap<String, String> = FxHashMap::default();
            let top_level_vars = collect_top_level_var_names(&parsed.program);

            for stmt in &parsed.program.body {
                if let Statement::ExpressionStatement(es) = stmt
                    && let Some(props) = extract_define_props_names(&es.expression)
                {
                    for p in props {
                        if !JS_GLOBALS_WHITELIST.contains(p.as_str()) && !top_level_vars.contains(&p)
                        {
                            info.prop_names.insert(p);
                        }
                    }
                } else if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        if let Some(init) = &d.init
                            && let Some(props) = extract_define_props_names(init)
                        {
                            for p in props {
                                if !JS_GLOBALS_WHITELIST.contains(p.as_str())
                                    && !top_level_vars.contains(&p)
                                {
                                    info.prop_names.insert(p);
                                }
                            }
                            match &d.id {
                                BindingPattern::BindingIdentifier(id) => {
                                    info.props_obj_name = Some(id.name.as_str().to_string());
                                }
                                BindingPattern::ObjectPattern(op) => {
                                    for bp in &op.properties {
                                        if let Some(k) = prop_static_name(&bp.key)
                                            && let BindingPattern::BindingIdentifier(id) = &bp.value
                                        {
                                            destructured_props
                                                .insert(id.name.as_str().to_string(), k.to_string());
                                            info.prop_names.insert(id.name.as_str().to_string());
                                        }
                                    }
                                    if let Some(r) = &op.rest
                                        && let BindingPattern::BindingIdentifier(id) = &r.argument
                                    {
                                        info.props_obj_name = Some(id.name.as_str().to_string());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }

            // Check mutations of `props.x` and destructured props in `<script setup>`.
            check_prop_var_mutations_in_program(
                &parsed.program,
                base,
                info.props_obj_name.as_deref(),
                &destructured_props,
                opts,
                out,
            );
            tmpl_props = Some(info);
        } else {
            for vo in collect_vue_objects(&parsed.program, true, false) {
                check_mutating_props_in_vue_obj(vo.obj, base, opts, out);
                if tmpl_props.is_none() || vo.is_sfc_export {
                    let prop_names = extract_options_prop_names(vo.obj);
                    tmpl_props = Some(MutatingPropsInfo { props_obj_name: None, prop_names });
                }
            }
        }
    }

    if let Some(info) = &tmpl_props
        && let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        let mut scopes = Vec::new();
        walk_template_mutating_props(root, tmpl_id, doc.source, info, opts, &mut scopes, out);
    }
}

fn check_mutating_props_in_vue_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    opts: NoMutatingPropsOptions,
    out: &mut Vec<Finding>,
) {
    let prop_names = extract_options_prop_names(obj);

    // Check `this.<prop>` mutations inside component methods/computed/etc.
    if !prop_names.is_empty() {
        let mut v = MutationVisitor {
            base,
            check_this_props: Some(&prop_names),
            props_obj_var: None,
            destructured_props: &FxHashMap::default(),
            template_props: None,
            template_scopes: &[],
            opts,
            out,
        };
        v.visit_object_expression(obj);
    }

    // Check `setup(props)` parameter mutations.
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
            let mut props_var: Option<String> = None;
            let mut destructured: FxHashMap<String, String> = FxHashMap::default();
            let pat = match &first.pattern {
                BindingPattern::AssignmentPattern(a) => &a.left,
                other => other,
            };
            match pat {
                BindingPattern::BindingIdentifier(id) => {
                    props_var = Some(id.name.as_str().to_string());
                }
                BindingPattern::ObjectPattern(op) => {
                    for bp in &op.properties {
                        if let Some(k) = prop_static_name(&bp.key)
                            && let BindingPattern::BindingIdentifier(id) = &bp.value
                        {
                            destructured.insert(id.name.as_str().to_string(), k.to_string());
                        }
                    }
                    if let Some(r) = &op.rest
                        && let BindingPattern::BindingIdentifier(id) = &r.argument
                    {
                        props_var = Some(id.name.as_str().to_string());
                    }
                }
                _ => {}
            }
            if props_var.is_some() || !destructured.is_empty() {
                let mut v = MutationVisitor {
                    base,
                    check_this_props: None,
                    props_obj_var: props_var.as_deref(),
                    destructured_props: &destructured,
                    template_props: None,
                    template_scopes: &[],
                    opts,
                    out,
                };
                if let Some(b) = body {
                    v.visit_function_body(b);
                } else if let Some(e) = arrow_expr {
                    v.visit_expression(e);
                }
            }
        }
    }
}

fn check_prop_var_mutations_in_program(
    program: &Program<'_>,
    base: u32,
    props_obj_var: Option<&str>,
    destructured_props: &FxHashMap<String, String>,
    opts: NoMutatingPropsOptions,
    out: &mut Vec<Finding>,
) {
    if props_obj_var.is_none() && destructured_props.is_empty() {
        return;
    }
    let mut v = MutationVisitor {
        base,
        check_this_props: None,
        props_obj_var,
        destructured_props,
        template_props: None,
        template_scopes: &[],
        opts,
        out,
    };
    v.visit_program(program);
}

fn walk_template_mutating_props(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    info: &MutatingPropsInfo,
    opts: NoMutatingPropsOptions,
    scopes: &mut Vec<FxHashSet<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                check_template_expr_mutating(
                    Interpolation::expression(node.span),
                    source,
                    info,
                    opts,
                    scopes,
                    false,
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
                    if let AttributeKind::Vue(dir) = &attr.kind
                        && let Some(val) = attr.value
                    {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        let is_two_way = canon == "model"
                            || (canon == "bind"
                                && dir.modifiers.iter().any(|m| m.slice(source) == "sync"));
                        if canon != "slot" && canon != "for" {
                            check_template_expr_mutating(
                                val.span,
                                source,
                                info,
                                opts,
                                scopes,
                                is_two_way,
                                out,
                            );
                        }
                    }
                }
                walk_template_mutating_props(root, id, source, info, opts, scopes, out);
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

fn check_template_expr_mutating(
    span: HtmlSpan,
    source: &str,
    info: &MutatingPropsInfo,
    opts: NoMutatingPropsOptions,
    scopes: &[FxHashSet<String>],
    is_two_way_directive: bool,
    out: &mut Vec<Finding>,
) {
    let raw = span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, trimmed) else {
        return;
    };

    if is_two_way_directive {
        if let Some((prop_name, depth)) = resolve_prop_chain(
            &expr,
            Some(&info.prop_names),
            info.props_obj_name.as_deref(),
            &FxHashMap::default(),
            Some(info),
            scopes,
        ) {
            let allowed_shallow = opts.shallow_only && depth > 0;
            if !allowed_shallow {
                let s = expr.span();
                out.push(Finding {
                    rule: RULE_NO_MUTATING_PROPS,
                    message: format!("Unexpected mutation of \"{prop_name}\" prop."),
                    start: base + s.start,
                    end: base + s.end,
                    edits: Vec::new(),
                });
            }
        }
        return;
    }

    let mut v = MutationVisitor {
        base,
        check_this_props: Some(&info.prop_names),
        props_obj_var: info.props_obj_name.as_deref(),
        destructured_props: &FxHashMap::default(),
        template_props: Some(info),
        template_scopes: scopes,
        opts,
        out,
    };
    v.visit_expression(&expr);
}

/// Resolves an expression to `(prop_name, nested_depth)` where `nested_depth == 0` means
/// direct prop (`prop`, `this.prop`, `props.prop`) and `nested_depth >= 1` means deeper property (`prop.a`, `props.a.b`).
fn resolve_prop_chain(
    expr: &Expression<'_>,
    this_props: Option<&FxHashSet<String>>,
    props_obj_var: Option<&str>,
    destructured_props: &FxHashMap<String, String>,
    template_props: Option<&MutatingPropsInfo>,
    template_scopes: &[FxHashSet<String>],
) -> Option<(String, usize)> {
    let mut chain: Vec<Option<String>> = Vec::new();
    let mut cur = unwrap_parens(expr);
    loop {
        match cur {
            Expression::StaticMemberExpression(m) => {
                chain.push(Some(m.property.name.as_str().to_string()));
                cur = unwrap_parens(&m.object);
            }
            Expression::ComputedMemberExpression(m) => {
                let key = string_literal_value(&m.expression).map(str::to_string);
                chain.push(key);
                cur = unwrap_parens(&m.object);
            }
            Expression::ChainExpression(c) => match &c.expression {
                oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                    chain.push(Some(m.property.name.as_str().to_string()));
                    cur = unwrap_parens(&m.object);
                }
                oxc_ast::ast::ChainElement::ComputedMemberExpression(m) => {
                    let key = string_literal_value(&m.expression).map(str::to_string);
                    chain.push(key);
                    cur = unwrap_parens(&m.object);
                }
                _ => break,
            },
            _ => break,
        }
    }
    chain.reverse();

    match cur {
        Expression::ThisExpression(_) => {
            let props = this_props?;
            let first = chain.first()?.as_ref()?;
            if props.contains(first.as_str()) {
                return Some((first.clone(), chain.len() - 1));
            }
            None
        }
        Expression::Identifier(id) => {
            let name = id.name.as_str();
            if template_scopes.iter().any(|s| s.contains(name)) {
                return None;
            }
            if props_obj_var == Some(name) {
                let first = chain.first()?.as_ref()?;
                return Some((first.clone(), chain.len() - 1));
            }
            if let Some(prop_name) = destructured_props.get(name) {
                // Destructured prop local variable: mutating `local = 1` does NOT mutate prop, only `local.x = 1` or `local.push()`!
                if !chain.is_empty() {
                    return Some((prop_name.clone(), chain.len()));
                }
                return None;
            }
            if let Some(tp) = template_props
                && tp.prop_names.contains(name)
            {
                return Some((name.to_string(), chain.len()));
            }
            None
        }
        _ => None,
    }
}

struct MutationVisitor<'a> {
    base: u32,
    check_this_props: Option<&'a FxHashSet<String>>,
    props_obj_var: Option<&'a str>,
    destructured_props: &'a FxHashMap<String, String>,
    template_props: Option<&'a MutatingPropsInfo>,
    template_scopes: &'a [FxHashSet<String>],
    opts: NoMutatingPropsOptions,
    out: &'a mut Vec<Finding>,
}

impl MutationVisitor<'_> {
    fn check_assignment_target(&mut self, target: &AssignmentTarget<'_>, report_span: Span) {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                if let Some(tp) = self.template_props
                    && !self.template_scopes.iter().any(|s| s.contains(id.name.as_str()))
                    && tp.prop_names.contains(id.name.as_str())
                {
                    self.report(id.name.as_str(), report_span);
                }
            }
            AssignmentTarget::StaticMemberExpression(m) => {
                if let Some((prop, depth)) = self.resolve_member_chain(&m.object, Some(m.property.name.as_str()))
                    && (!self.opts.shallow_only || depth == 0)
                {
                    self.report(&prop, report_span);
                }
            }
            AssignmentTarget::ComputedMemberExpression(m) => {
                let key = string_literal_value(&m.expression);
                if let Some((prop, depth)) = self.resolve_member_chain(&m.object, key)
                    && (!self.opts.shallow_only || depth == 0)
                {
                    self.report(&prop, report_span);
                }
            }
            _ => {}
        }
    }

    fn resolve_member_chain(
        &self,
        obj: &Expression<'_>,
        prop: Option<&str>,
    ) -> Option<(String, usize)> {
        if let Some((name, depth)) = resolve_prop_chain(
            obj,
            self.check_this_props,
            self.props_obj_var,
            self.destructured_props,
            self.template_props,
            self.template_scopes,
        ) {
            return Some((name, depth + 1));
        }
        match unwrap_parens(obj) {
            Expression::ThisExpression(_) => {
                let p = prop?;
                if self.check_this_props?.contains(p) {
                    return Some((p.to_string(), 0));
                }
                None
            }
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if self.template_scopes.iter().any(|s| s.contains(name)) {
                    return None;
                }
                if self.props_obj_var == Some(name) {
                    let p = prop?;
                    return Some((p.to_string(), 0));
                }
                if let Some(prop_name) = self.destructured_props.get(name) {
                    return Some((prop_name.clone(), 1));
                }
                None
            }
            _ => None,
        }
    }

    fn report(&mut self, name: &str, span: Span) {
        self.out.push(Finding {
            rule: RULE_NO_MUTATING_PROPS,
            message: format!("Unexpected mutation of \"{name}\" prop."),
            start: self.base + span.start,
            end: self.base + span.end,
            edits: Vec::new(),
        });
    }
}

impl<'a> Visit<'a> for MutationVisitor<'_> {
    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        self.check_assignment_target(&expr.left, expr.left.span());
        walk::walk_assignment_expression(self, expr);
    }

    fn visit_update_expression(&mut self, expr: &UpdateExpression<'a>) {
        match &expr.argument {
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                if let Some(tp) = self.template_props
                    && !self.template_scopes.iter().any(|s| s.contains(id.name.as_str()))
                    && tp.prop_names.contains(id.name.as_str())
                {
                    self.report(id.name.as_str(), expr.span);
                }
            }
            oxc_ast::ast::SimpleAssignmentTarget::StaticMemberExpression(m) => {
                if let Some((prop, depth)) =
                    self.resolve_member_chain(&m.object, Some(m.property.name.as_str()))
                    && (!self.opts.shallow_only || depth == 0)
                {
                    self.report(&prop, expr.span);
                }
            }
            oxc_ast::ast::SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                let key = string_literal_value(&m.expression);
                if let Some((prop, depth)) = self.resolve_member_chain(&m.object, key)
                    && (!self.opts.shallow_only || depth == 0)
                {
                    self.report(&prop, expr.span);
                }
            }
            _ => {}
        }
        walk::walk_update_expression(self, expr);
    }

    fn visit_unary_expression(&mut self, expr: &UnaryExpression<'a>) {
        if expr.operator == UnaryOperator::Delete
            && let Some((prop, depth)) = resolve_prop_chain(
                &expr.argument,
                self.check_this_props,
                self.props_obj_var,
                self.destructured_props,
                self.template_props,
                self.template_scopes,
            )
            && (!self.opts.shallow_only || depth == 0)
        {
            self.report(&prop, expr.argument.span());
        }
        walk::walk_unary_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.opts.shallow_only {
            let member = match unwrap_parens(&call.callee) {
                Expression::StaticMemberExpression(m) => Some(m.as_ref()),
                Expression::ChainExpression(c) => match &c.expression {
                    oxc_ast::ast::ChainElement::StaticMemberExpression(m) => Some(m.as_ref()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(m) = member {
                if MUTATING_ARRAY_METHODS.contains(m.property.name.as_str()) {
                    if let Some((prop, _)) = resolve_prop_chain(
                        &m.object,
                        self.check_this_props,
                        self.props_obj_var,
                        self.destructured_props,
                        self.template_props,
                        self.template_scopes,
                    ) {
                        self.report(&prop, m.span);
                    } else if let Expression::Identifier(id) = unwrap_parens(&m.object)
                        && let Some(prop) = self.destructured_props.get(id.name.as_str())
                    {
                        self.report(prop, m.span);
                    }
                } else if m.property.name == "assign"
                    && matches!(unwrap_parens(&m.object), Expression::Identifier(id) if id.name == "Object")
                    && let Some(first_arg) = call.arguments.first().and_then(Argument::as_expression)
                {
                    if let Some((prop, _)) = resolve_prop_chain(
                        first_arg,
                        self.check_this_props,
                        self.props_obj_var,
                        self.destructured_props,
                        self.template_props,
                        self.template_scopes,
                    ) {
                        self.report(&prop, call.span);
                    } else if let Expression::Identifier(id) = unwrap_parens(first_arg)
                        && let Some(prop) = self.destructured_props.get(id.name.as_str())
                    {
                        self.report(prop, call.span);
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

// ---------------------------------------------------------------------------
// 2. `vue/no-undef-properties`
// ---------------------------------------------------------------------------

struct TemplatePropRef {
    name: String,
    span: Span,
}

fn check_no_undef_properties_sfc(
    doc: &SfcDocument<'_>,
    opts: &NoUndefPropertiesOptions,
    out: &mut Vec<Finding>,
) {
    let mut tmpl_refs: Vec<TemplatePropRef> = Vec::new();
    let mut is_functional_template = false;
    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        if let NodeKind::Element(tmpl_el) = &root[tmpl_id].kind
            && get_plain_attr(tmpl_el, doc.source, "functional").is_some()
        {
            is_functional_template = true;
        }
        let mut scopes = Vec::new();
        if is_functional_template {
            let mut func_scope = FxHashSet::default();
            for n in [
                "props",
                "data",
                "slots",
                "children",
                "parent",
                "listeners",
                "injections",
                "scopedSlots",
            ] {
                func_scope.insert(n.to_string());
            }
            scopes.push(func_scope);
        }
        collect_template_vm_refs(root, tmpl_id, doc.source, &mut scopes, &mut tmpl_refs);
    }
    for style in &doc.styles {
        collect_style_v_bind_refs(style.content, style.content_span.start, &mut tmpl_refs);
    }

    let has_script_setup = doc.scripts.iter().any(|s| s.setup);
    let mut setup_defined: FxHashSet<String> = FxHashSet::default();
    let mut setup_has_unknown = false;
    let mut checked_template = false;

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let base = script.content_span.start;
        if script.setup {
            setup_defined.extend(collect_top_level_var_names(&parsed.program));
            for stmt in &parsed.program.body {
                if let Statement::ExpressionStatement(es) = stmt {
                    if let Some(props) = extract_define_props_names(&es.expression) {
                        setup_defined.extend(props);
                    } else if is_unknown_define_props(&es.expression) {
                        setup_has_unknown = true;
                    }
                    if let Some(m) = extract_define_model_name(&es.expression) {
                        setup_defined.insert(m);
                    }
                } else if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        if let Some(init) = &d.init {
                            if let Some(props) = extract_define_props_names(init) {
                                setup_defined.extend(props);
                            } else if is_unknown_define_props(init) {
                                setup_has_unknown = true;
                            }
                            if let Some(m) = extract_define_model_name(init) {
                                setup_defined.insert(m);
                            }
                        }
                    }
                }
            }
            if !setup_has_unknown {
                report_undef_refs(&setup_defined, &tmpl_refs, opts, out);
            }
            checked_template = true;
        } else {
            for vo in collect_vue_objects(&parsed.program, true, false) {
                let pass_tmpl = !has_script_setup && !checked_template && vo.is_sfc_export;
                check_undef_properties_in_vue_obj(
                    vo.obj,
                    base,
                    opts,
                    if pass_tmpl { Some(&tmpl_refs) } else { None },
                    out,
                );
                if pass_tmpl {
                    checked_template = true;
                }
            }
        }
    }
}

struct ThisRefCollector<'a> {
    base: u32,
    this_aliases: FxHashSet<String>,
    refs: &'a mut Vec<TemplatePropRef>,
}

impl ThisRefCollector<'_> {
    fn is_this_or_alias(&self, expr: &Expression<'_>) -> bool {
        match unwrap_parens(expr) {
            Expression::ThisExpression(_) => true,
            Expression::Identifier(id) => self.this_aliases.contains(id.name.as_str()),
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for ThisRefCollector<'_> {
    fn visit_variable_declarator(&mut self, d: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &d.init
            && self.is_this_or_alias(init)
        {
            match &d.id {
                BindingPattern::BindingIdentifier(id) => {
                    self.this_aliases.insert(id.name.as_str().to_string());
                }
                BindingPattern::ObjectPattern(op) => {
                    for bp in &op.properties {
                        if let Some(k) = prop_static_name(&bp.key) {
                            let ks = bp.key.span();
                            self.refs.push(TemplatePropRef {
                                name: k.to_string(),
                                span: Span::new(self.base + ks.start, self.base + ks.end),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
        if self.is_this_or_alias(&m.object) {
            self.refs.push(TemplatePropRef {
                name: m.property.name.as_str().to_string(),
                span: Span::new(self.base + m.property.span.start, self.base + m.property.span.end),
            });
        }
        walk::walk_static_member_expression(self, m);
    }
}

fn check_undef_properties_in_vue_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    opts: &NoUndefPropertiesOptions,
    tmpl_refs: Option<&[TemplatePropRef]>,
    out: &mut Vec<Finding>,
) {
    let mut defined: FxHashSet<String> = FxHashSet::default();
    let mut has_unknown = false;
    collect_vue_obj_defined_props(obj, &mut defined, &mut has_unknown);
    if has_unknown {
        return;
    }

    let mut refs: Vec<TemplatePropRef> = Vec::new();
    // Collect `watch` keys and string handler method names.
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop
            && prop_static_name(&p.key) == Some("watch")
            && let Expression::ObjectExpression(wo) = unwrap_parens(&p.value)
        {
            for wp in &wo.properties {
                let (k, val_opt) = match wp {
                    ObjectPropertyKind::ObjectProperty(op) => (&op.key, Some(&op.value)),
                    ObjectPropertyKind::MethodProperty(mp) => (&mp.key, None),
                    ObjectPropertyKind::SpreadProperty(_) => continue,
                };
                if let Some(path) = prop_static_name(k)
                    && let Some(root_name) = path.split('.').next()
                {
                    let ks = k.span();
                    refs.push(TemplatePropRef {
                        name: root_name.to_string(),
                        span: Span::new(base + ks.start, base + ks.end),
                    });
                }
                if let Some(val) = val_opt {
                    collect_watch_handler_refs(val, base, &mut refs);
                }
            }
        }
    }
    let mut collector =
        ThisRefCollector { base, this_aliases: FxHashSet::default(), refs: &mut refs };
    collector.visit_object_expression(obj);

    if let Some(trefs) = tmpl_refs {
        for r in trefs {
            refs.push(TemplatePropRef { name: r.name.clone(), span: r.span });
        }
    }

    report_undef_refs(&defined, &refs, opts, out);
}

fn collect_watch_handler_refs(val: &Expression<'_>, base: u32, refs: &mut Vec<TemplatePropRef>) {
    match unwrap_parens(val) {
        Expression::StringLiteral(s) => {
            if let Some(name) = s.value.as_str() {
                refs.push(TemplatePropRef {
                    name: name.to_string(),
                    span: Span::new(base + s.span.start, base + s.span.end),
                });
            }
        }
        Expression::ObjectExpression(ho) => {
            for hp in &ho.properties {
                if let ObjectPropertyKind::ObjectProperty(hop) = hp
                    && prop_static_name(&hop.key) == Some("handler")
                {
                    collect_watch_handler_refs(&hop.value, base, refs);
                }
            }
        }
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                if let Some(e) = el.as_expression() {
                    collect_watch_handler_refs(e, base, refs);
                }
            }
        }
        _ => {}
    }
}

fn report_undef_refs(
    defined: &FxHashSet<String>,
    refs: &[TemplatePropRef],
    opts: &NoUndefPropertiesOptions,
    out: &mut Vec<Finding>,
) {
    let mut reported_names: FxHashSet<String> = FxHashSet::default();
    for r in refs {
        if defined.contains(&r.name)
            || VUE_RESERVED_PROPS.contains(r.name.as_str())
            || JS_GLOBALS_WHITELIST.contains(r.name.as_str())
            || opts.ignores.is_match(&r.name)
            || !reported_names.insert(r.name.clone())
        {
            continue;
        }
        out.push(Finding {
            rule: RULE_NO_UNDEF_PROPERTIES,
            message: format!("'{}' is not defined.", r.name),
            start: r.span.start,
            end: r.span.end,
            edits: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// 3. `vue/no-unused-properties`
// ---------------------------------------------------------------------------

struct DeclaredComponentProp {
    name: String,
    group: &'static str,
    span: Span,
    is_public_jsdoc: bool,
    deep_children: Vec<(String, Span)>,
}

fn check_no_unused_properties_sfc(
    doc: &SfcDocument<'_>,
    opts: &NoUnusedPropertiesOptions,
    out: &mut Vec<Finding>,
) {
    let mut tmpl_used_names: FxHashSet<String> = FxHashSet::default();
    let mut tmpl_used_nested: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
    let mut tmpl_whole_used: FxHashSet<String> = FxHashSet::default();
    let mut tmpl_ref_names: FxHashSet<String> = FxHashSet::default();

    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        let mut scopes = Vec::new();
        collect_template_used_props(
            root,
            tmpl_id,
            doc.source,
            &mut scopes,
            &mut tmpl_used_names,
            &mut tmpl_used_nested,
            &mut tmpl_whole_used,
            &mut tmpl_ref_names,
        );
    }
    for style in &doc.styles {
        let mut style_refs = Vec::new();
        collect_style_v_bind_refs(style.content, style.content_span.start, &mut style_refs);
        for r in style_refs {
            tmpl_used_names.insert(r.name);
        }
    }

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed = Source::from_str(script.content, script_source_type(script.lang), &allocator)
            .parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        let base = script.content_span.start;

        if script.setup && opts.groups.contains("props") {
            let mut declared: Vec<DeclaredComponentProp> = Vec::new();
            let mut props_var: Option<String> = None;
            let mut props_destructured_used: FxHashSet<String> = FxHashSet::default();

            for stmt in &parsed.program.body {
                if let Statement::ExpressionStatement(es) = stmt {
                    collect_define_props_decls(&es.expression, base, &mut declared);
                    if let Some((m_name, m_span)) = extract_define_model_decl(&es.expression, base) {
                        declared.push(DeclaredComponentProp {
                            name: m_name,
                            group: "props",
                            span: m_span,
                            is_public_jsdoc: false,
                            deep_children: Vec::new(),
                        });
                    }
                } else if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        if let Some(init) = &d.init {
                            let before = declared.len();
                            collect_define_props_decls(init, base, &mut declared);
                            if declared.len() > before {
                                match &d.id {
                                    BindingPattern::BindingIdentifier(id) => {
                                        props_var = Some(id.name.as_str().to_string());
                                    }
                                    BindingPattern::ObjectPattern(op) => {
                                        for bp in &op.properties {
                                            if let Some(k) = prop_static_name(&bp.key) {
                                                props_destructured_used.insert(k.to_string());
                                            }
                                        }
                                        if op.rest.is_some() {
                                            props_var = Some("*".to_string());
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }

            let mut used = tmpl_used_names.clone();
            used.extend(props_destructured_used);
            let mut all_props_used = used.contains("$props");
            if let Some(pv) = &props_var {
                if pv == "*" || tmpl_whole_used.contains(pv) {
                    all_props_used = true;
                } else {
                    if let Some(nested) = tmpl_used_nested.get(pv) {
                        used.extend(nested.iter().cloned());
                    }
                    collect_obj_var_member_uses(
                        &parsed.program,
                        pv,
                        opts.unknown_member_as_unreferenced,
                        opts.return_as_unreferenced,
                        &mut used,
                        &mut all_props_used,
                    );
                }
            }

            if !all_props_used {
                for decl in declared {
                    if !used.contains(&decl.name) {
                        out.push(Finding {
                            rule: RULE_NO_UNUSED_PROPERTIES,
                            message: format!("'{}' of property found, but never used.", decl.name),
                            start: decl.span.start,
                            end: decl.span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
        } else {
            for vo in collect_vue_objects(&parsed.program, true, false) {
                check_unused_properties_in_vue_obj(
                    vo.obj,
                    script.content,
                    base,
                    opts,
                    &tmpl_used_names,
                    &tmpl_ref_names,
                    &tmpl_used_nested,
                    &tmpl_whole_used,
                    true,
                    out,
                );
            }
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn check_unused_properties_in_vue_obj(
    obj: &ObjectExpression<'_>,
    script_src: &str,
    base: u32,
    opts: &NoUnusedPropertiesOptions,
    tmpl_used: &FxHashSet<String>,
    tmpl_refs: &FxHashSet<String>,
    tmpl_nested: &FxHashMap<String, FxHashSet<String>>,
    tmpl_whole_used: &FxHashSet<String>,
    include_template: bool,
    out: &mut Vec<Finding>,
) {
    let declared = collect_options_declared_props(obj, script_src, base, opts);
    if declared.is_empty() {
        return;
    }

    let mut used: FxHashSet<String> = if include_template {
        tmpl_used.clone()
    } else {
        FxHashSet::default()
    };
    let mut nested_used: FxHashMap<String, FxHashSet<String>> = if include_template {
        tmpl_nested.clone()
    } else {
        FxHashMap::default()
    };
    let mut all_used = false;
    let mut all_props_used = used.contains("$props");
    let mut deep_all_used: FxHashSet<String> = if include_template {
        tmpl_whole_used.clone()
    } else {
        FxHashSet::default()
    };

    // Collect `this.x`, `this.x.y`, `watch` keys & handler strings, `expose` names, `setup(props)` & `render(props)` uses.
    collect_options_internal_uses(
        obj,
        opts,
        &mut used,
        &mut nested_used,
        &mut deep_all_used,
        &mut all_used,
        &mut all_props_used,
    );

    if all_used {
        return;
    }

    for decl in declared {
        if decl.group == "props" && all_props_used {
            continue;
        }
        if decl.group == "setup" && tmpl_refs.contains(&decl.name) {
            continue;
        }
        if opts.ignore_public_members && decl.is_public_jsdoc && decl.group != "props" {
            continue;
        }
        if used.contains(&decl.name) {
            if opts.deep_data
                && matches!(decl.group, "data" | "asyncData")
                && !deep_all_used.contains(&decl.name)
            {
                let child_used = nested_used.get(&decl.name);
                for (child_name, child_span) in &decl.deep_children {
                    if !child_used.is_some_and(|s| s.contains(child_name)) {
                        out.push(Finding {
                            rule: RULE_NO_UNUSED_PROPERTIES,
                            message: format!(
                                "'{}.{child_name}' of data found, but never used.",
                                decl.name
                            ),
                            start: child_span.start,
                            end: child_span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
            continue;
        }
        let label = match decl.group {
            "props" => "property",
            "data" => "data",
            "asyncData" => "async data",
            "computed" => "computed property",
            "methods" => "method",
            "setup" => "property returned from `setup()`",
            "inject" => "inject",
            other => other,
        };
        out.push(Finding {
            rule: RULE_NO_UNUSED_PROPERTIES,
            message: format!("'{}' of {label} found, but never used.", decl.name),
            start: decl.span.start,
            end: decl.span.end,
            edits: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// 4. `script/no-use-computed-property-like-method`
// ---------------------------------------------------------------------------

fn check_no_use_computed_like_method_sfc(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    let mut tmpl_calls: Vec<(String, Span)> = Vec::new();
    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        let mut scopes = Vec::new();
        collect_template_bare_calls(root, tmpl_id, doc.source, &mut scopes, &mut tmpl_calls);
    }

    let mut checked_template = false;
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
        let base = script.content_span.start;
        for vo in collect_vue_objects(&parsed.program, true, false) {
            let pass_tmpl = !checked_template && vo.is_sfc_export;
            check_computed_like_method_in_obj(
                vo.obj,
                base,
                if pass_tmpl { Some(&tmpl_calls) } else { None },
                out,
            );
            if pass_tmpl {
                checked_template = true;
            }
        }
    }
}

fn check_computed_like_method_in_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    tmpl_calls: Option<&[(String, Span)]>,
    out: &mut Vec<Finding>,
) {
    // 1. Classify which `data` / `props` / `methods` / `computed` can be functions.
    let mut non_fn_props = FxHashSet::default();
    let mut computed_may_return_fn: FxHashMap<String, bool> = FxHashMap::default();
    let mut method_may_return_fn: FxHashMap<String, bool> = FxHashMap::default();

    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("data") => {
                if let Some(body) = &m.value.body {
                    for stmt in &body.statements {
                        if let Statement::ReturnStatement(r) = stmt
                            && let Some(arg) = &r.argument
                            && let Expression::ObjectExpression(d_obj) = unwrap_parens(arg)
                        {
                            for dp in &d_obj.properties {
                                if let ObjectPropertyKind::ObjectProperty(dp_prop) = dp
                                    && let Some(name) = prop_static_name(&dp_prop.key)
                                    && expr_is_definitely_non_function(&dp_prop.value)
                                {
                                    non_fn_props.insert(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
            ObjectPropertyKind::ObjectProperty(p) => match prop_static_name(&p.key) {
                Some("props") => {
                    if let Expression::ObjectExpression(po) = unwrap_parens(&p.value) {
                        for pp in &po.properties {
                            if let ObjectPropertyKind::ObjectProperty(prop_def) = pp
                                && let Some(name) = prop_static_name(&prop_def.key)
                                && prop_def_is_definitely_non_function(&prop_def.value)
                            {
                                non_fn_props.insert(name.to_string());
                            }
                        }
                    }
                }
                Some("data") => {
                    let data_obj = extract_returned_object_from_fn(&p.value);
                    if let Some(d_obj) = data_obj {
                        for dp in &d_obj.properties {
                            if let ObjectPropertyKind::ObjectProperty(dp_prop) = dp
                                && let Some(name) = prop_static_name(&dp_prop.key)
                                && expr_is_definitely_non_function(&dp_prop.value)
                            {
                                non_fn_props.insert(name.to_string());
                            }
                        }
                    }
                }
                Some("methods") => {
                    if let Expression::ObjectExpression(mo) = unwrap_parens(&p.value) {
                        for mp in &mo.properties {
                            match mp {
                                ObjectPropertyKind::MethodProperty(m) => {
                                    if let Some(name) = prop_static_name(&m.key) {
                                        let can_fn = fn_body_may_return_fn(
                                            m.value.body.as_deref(),
                                            None,
                                            &non_fn_props,
                                            &FxHashMap::default(),
                                        );
                                        method_may_return_fn.insert(name.to_string(), can_fn);
                                    }
                                }
                                ObjectPropertyKind::ObjectProperty(mp_prop) => {
                                    if let Some(name) = prop_static_name(&mp_prop.key) {
                                        let can_fn = expr_fn_may_return_fn(
                                            &mp_prop.value,
                                            &non_fn_props,
                                            &FxHashMap::default(),
                                        );
                                        method_may_return_fn.insert(name.to_string(), can_fn);
                                    }
                                }
                                ObjectPropertyKind::SpreadProperty(_) => {}
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    // Collect computed properties (2 passes so computed returning another non-fn computed is resolved).
    for _pass in 0..2 {
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            if prop_static_name(&p.key) != Some("computed") {
                continue;
            }
            let Expression::ObjectExpression(co) = unwrap_parens(&p.value) else {
                continue;
            };
            for cp in &co.properties {
                match cp {
                    ObjectPropertyKind::MethodProperty(m) => {
                        if let Some(name) = prop_static_name(&m.key) {
                            let can_fn = fn_body_may_return_fn(
                                m.value.body.as_deref(),
                                None,
                                &non_fn_props,
                                &method_may_return_fn,
                            );
                            if !can_fn {
                                non_fn_props.insert(name.to_string());
                            }
                            computed_may_return_fn.insert(name.to_string(), can_fn);
                        }
                    }
                    ObjectPropertyKind::ObjectProperty(cp_prop) => {
                        if let Some(name) = prop_static_name(&cp_prop.key) {
                            let target_expr = if let Expression::ObjectExpression(get_set) =
                                unwrap_parens(&cp_prop.value)
                            {
                                get_set.properties.iter().find_map(|gp| match gp {
                                    ObjectPropertyKind::ObjectProperty(g)
                                        if prop_static_name(&g.key) == Some("get") =>
                                    {
                                        Some(&g.value)
                                    }
                                    _ => None,
                                })
                            } else {
                                Some(&cp_prop.value)
                            };
                            let can_fn = if let Some(te) = target_expr {
                                expr_fn_may_return_fn(te, &non_fn_props, &method_may_return_fn)
                            } else if let Expression::ObjectExpression(get_set) =
                                unwrap_parens(&cp_prop.value)
                            {
                                get_set
                                    .properties
                                    .iter()
                                    .find_map(|gp| match gp {
                                        ObjectPropertyKind::MethodProperty(gm)
                                            if prop_static_name(&gm.key) == Some("get") =>
                                        {
                                            Some(fn_body_may_return_fn(
                                                gm.value.body.as_deref(),
                                                None,
                                                &non_fn_props,
                                                &method_may_return_fn,
                                            ))
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or(true)
                            } else {
                                true
                            };
                            if !can_fn {
                                non_fn_props.insert(name.to_string());
                            }
                            computed_may_return_fn.insert(name.to_string(), can_fn);
                        }
                    }
                    ObjectPropertyKind::SpreadProperty(_) => {}
                }
            }
        }
    }

    if computed_may_return_fn.is_empty() {
        return;
    }

    // 2. Find `this.<computed>()` or `vm.<computed>()` calls inside `obj`.
    let mut finder = ComputedCallFinder {
        base,
        this_aliases: FxHashSet::default(),
        computed_may_return_fn: &computed_may_return_fn,
        out,
    };
    finder.visit_object_expression(obj);

    // 3. Find `<computed>()` calls in template.
    if let Some(calls) = tmpl_calls {
        for (name, span) in calls {
            if computed_may_return_fn.get(name.as_str()) == Some(&false) {
                out.push(Finding {
                    rule: RULE_NO_USE_COMPUTED_LIKE_METHOD,
                    message: format!("Use {name} instead of {name}()."),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
        }
    }
}

fn prop_def_is_definitely_non_function(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::Identifier(id) => NATIVE_NON_FN_PROP_TYPES.contains(id.name.as_str()),
        Expression::ArrayExpression(arr) => arr.elements.iter().all(|el| {
            el.as_expression().is_some_and(|e| {
                matches!(unwrap_parens(e), Expression::Identifier(id) if NATIVE_NON_FN_PROP_TYPES.contains(id.name.as_str()))
            })
        }),
        Expression::ObjectExpression(obj) => obj.properties.iter().any(|p| {
            if let ObjectPropertyKind::ObjectProperty(op) = p
                && prop_static_name(&op.key) == Some("type")
            {
                prop_def_is_definitely_non_function(&op.value)
            } else {
                false
            }
        }),
        _ => false,
    }
}

fn expr_is_definitely_non_function(expr: &Expression<'_>) -> bool {
    matches!(
        unwrap_parens(expr),
        Expression::ObjectExpression(_)
            | Expression::ArrayExpression(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::BinaryExpression(_)
            | Expression::UnaryExpression(_)
            | Expression::UpdateExpression(_)
    )
}

fn expr_fn_may_return_fn(
    expr: &Expression<'_>,
    non_fn_props: &FxHashSet<String>,
    method_may_return_fn: &FxHashMap<String, bool>,
) -> bool {
    match unwrap_parens(expr) {
        Expression::FunctionExpression(f) => {
            fn_body_may_return_fn(f.body.as_deref(), None, non_fn_props, method_may_return_fn)
        }
        Expression::ArrowFunctionExpression(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => {
                fn_body_may_return_fn(Some(b.as_ref()), None, non_fn_props, method_may_return_fn)
            }
            _ => fn_body_may_return_fn(None, a.get_expression(), non_fn_props, method_may_return_fn),
        },
        _ => true,
    }
}

fn fn_body_may_return_fn(
    body: Option<&oxc_ast::ast::FunctionBody<'_>>,
    arrow_expr: Option<&Expression<'_>>,
    non_fn_props: &FxHashSet<String>,
    method_may_return_fn: &FxHashMap<String, bool>,
) -> bool {
    if let Some(expr) = arrow_expr {
        return return_expr_may_be_fn(expr, non_fn_props, method_may_return_fn);
    }
    let Some(body) = body else {
        return false;
    };

    let mut finder = ReturnFinder { non_fn_props, method_may_return_fn, may_be_fn: false };
    finder.visit_function_body(body);
    finder.may_be_fn
}

struct ComputedCallFinder<'a> {
    base: u32,
    this_aliases: FxHashSet<String>,
    computed_may_return_fn: &'a FxHashMap<String, bool>,
    out: &'a mut Vec<Finding>,
}

impl<'a> Visit<'a> for ComputedCallFinder<'_> {
    fn visit_variable_declarator(&mut self, d: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &d.init
            && matches!(unwrap_parens(init), Expression::ThisExpression(_))
            && let BindingPattern::BindingIdentifier(id) = &d.id
        {
            self.this_aliases.insert(id.name.as_str().to_string());
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = unwrap_parens(&call.callee) {
            let is_this = match unwrap_parens(&m.object) {
                Expression::ThisExpression(_) => true,
                Expression::Identifier(id) => self.this_aliases.contains(id.name.as_str()),
                _ => false,
            };
            if is_this && self.computed_may_return_fn.get(m.property.name.as_str()) == Some(&false) {
                let name = m.property.name.as_str();
                self.out.push(Finding {
                    rule: RULE_NO_USE_COMPUTED_LIKE_METHOD,
                    message: format!("Use this.{name} instead of this.{name}()."),
                    start: self.base + call.span.start,
                    end: self.base + call.span.end,
                    edits: Vec::new(),
                });
            }
        }
        walk::walk_call_expression(self, call);
    }
}

struct ReturnFinder<'a> {
    non_fn_props: &'a FxHashSet<String>,
    method_may_return_fn: &'a FxHashMap<String, bool>,
    may_be_fn: bool,
}

impl<'a> Visit<'a> for ReturnFinder<'_> {
    fn visit_function(&mut self, _f: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _f: &ArrowFunctionExpression<'a>) {}
    fn visit_return_statement(&mut self, ret: &ReturnStatement<'a>) {
        if let Some(arg) = &ret.argument
            && return_expr_may_be_fn(arg, self.non_fn_props, self.method_may_return_fn)
        {
            self.may_be_fn = true;
        }
    }
}

fn return_expr_may_be_fn(
    expr: &Expression<'_>,
    non_fn_props: &FxHashSet<String>,
    method_may_return_fn: &FxHashMap<String, bool>,
) -> bool {
    let e = unwrap_parens(expr);
    if expr_is_definitely_non_function(e) {
        return false;
    }
    match e {
        Expression::ConditionalExpression(c) => {
            return_expr_may_be_fn(&c.consequent, non_fn_props, method_may_return_fn)
                || return_expr_may_be_fn(&c.alternate, non_fn_props, method_may_return_fn)
        }
        Expression::StaticMemberExpression(m)
            if matches!(unwrap_parens(&m.object), Expression::ThisExpression(_)) =>
        {
            !non_fn_props.contains(m.property.name.as_str())
        }
        Expression::CallExpression(call)
            if let Expression::StaticMemberExpression(m) = unwrap_parens(&call.callee)
                && matches!(unwrap_parens(&m.object), Expression::ThisExpression(_)) =>
        {
            method_may_return_fn.get(m.property.name.as_str()).copied().unwrap_or(true)
        }
        _ => true,
    }
}

fn collect_template_bare_calls(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    out: &mut Vec<(String, Span)>,
) {
    struct TmplCallVisitor<'a> {
        base: u32,
        scopes: &'a [FxHashSet<String>],
        out: &'a mut Vec<(String, Span)>,
    }
    impl<'a> Visit<'a> for TmplCallVisitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&call.callee)
                && !self.scopes.iter().any(|s| s.contains(id.name.as_str()))
            {
                self.out.push((
                    id.name.as_str().to_string(),
                    Span::new(self.base + call.span.start, self.base + call.span.end),
                ));
            }
            walk::walk_call_expression(self, call);
        }
    }

    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                let sp = Interpolation::expression(node.span);
                let raw = sp.slice(source);
                let leading = raw.len() - raw.trim_start().len();
                let base = sp.start + u32::try_from(leading).unwrap_or(0);
                let allocator = Allocator::default();
                if let Ok(expr) = parse_expression(&allocator, raw.trim()) {
                    let mut v = TmplCallVisitor { base, scopes, out };
                    v.visit_expression(&expr);
                }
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
                        if canon != "slot" && canon != "for" {
                            let raw = val.span.slice(source);
                            let leading = raw.len() - raw.trim_start().len();
                            let base = val.span.start + u32::try_from(leading).unwrap_or(0);
                            let allocator = Allocator::default();
                            if let Ok(expr) = parse_expression(&allocator, raw.trim()) {
                                let mut v = TmplCallVisitor { base, scopes, out };
                                v.visit_expression(&expr);
                            }
                        }
                    }
                }
                collect_template_bare_calls(root, id, source, scopes, out);
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Shared extraction helpers
// ---------------------------------------------------------------------------

fn collect_top_level_var_names(program: &Program<'_>) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(imp) if !imp.import_kind.is_type() => {
                if let Some(specs) = &imp.specifiers {
                    for spec in specs {
                        match spec {
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                out.insert(s.local.name.as_str().to_string());
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                out.insert(s.local.name.as_str().to_string());
                            }
                            ImportDeclarationSpecifier::ImportSpecifier(s)
                                if !s.import_kind.is_type() =>
                            {
                                out.insert(s.local.name.as_str().to_string());
                            }
                            ImportDeclarationSpecifier::ImportSpecifier(_) => {}
                        }
                    }
                }
            }
            Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    collect_binding_names(&d.id, &mut out);
                }
            }
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    out.insert(id.name.as_str().to_string());
                }
            }
            Statement::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    out.insert(id.name.as_str().to_string());
                }
            }
            Statement::TSEnumDeclaration(e) => {
                out.insert(e.id.name.as_str().to_string());
            }
            _ => {}
        }
    }
    out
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

fn extract_define_props_names(expr: &Expression<'_>) -> Option<Vec<String>> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return None;
    };
    let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
        return None;
    };
    if id.name == "withDefaults"
        && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
    {
        return extract_define_props_names(first);
    }
    if id.name != "defineProps" {
        return None;
    }
    let mut names = Vec::new();
    if let Some(arg) = call.arguments.first().and_then(Argument::as_expression) {
        match unwrap_parens(arg) {
            Expression::ArrayExpression(arr) => {
                for el in &arr.elements {
                    if let Some(e) = el.as_expression()
                        && let Some(s) = string_literal_value(e)
                    {
                        names.push(s.to_string());
                    }
                }
            }
            Expression::ObjectExpression(obj) => {
                for prop in &obj.properties {
                    if let ObjectPropertyKind::ObjectProperty(p) = prop
                        && let Some(s) = prop_static_name(&p.key)
                    {
                        names.push(s.to_string());
                    }
                }
            }
            _ => return None,
        }
    } else if let Some(ta) = &call.type_arguments
        && let Some(TSType::TSTypeLiteral(lit)) = ta.params.first()
    {
        for m in &lit.members {
            if let TSSignature::TSPropertySignature(ps) = m
                && let Some(s) = prop_static_name(&ps.key)
            {
                names.push(s.to_string());
            }
        }
    }
    Some(names)
}

fn is_unknown_define_props(expr: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return false;
    };
    let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
        return false;
    };
    if id.name == "withDefaults"
        && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
    {
        return is_unknown_define_props(first);
    }
    if id.name != "defineProps" {
        return false;
    }
    if let Some(arg) = call.arguments.first().and_then(Argument::as_expression) {
        return !matches!(
            unwrap_parens(arg),
            Expression::ArrayExpression(_) | Expression::ObjectExpression(_)
        );
    }
    if let Some(ta) = &call.type_arguments
        && let Some(ty) = ta.params.first()
    {
        return !matches!(ty, TSType::TSTypeLiteral(_));
    }
    false
}

fn collect_define_props_decls(
    expr: &Expression<'_>,
    base: u32,
    out: &mut Vec<DeclaredComponentProp>,
) {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return;
    };
    let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
        return;
    };
    if id.name == "withDefaults"
        && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
    {
        collect_define_props_decls(first, base, out);
        return;
    }
    if id.name != "defineProps" {
        return;
    }
    if let Some(arg) = call.arguments.first().and_then(Argument::as_expression) {
        match unwrap_parens(arg) {
            Expression::ArrayExpression(arr) => {
                for el in &arr.elements {
                    if let Some(e) = el.as_expression()
                        && let Some(s) = string_literal_value(e)
                    {
                        let sp = e.span();
                        out.push(DeclaredComponentProp {
                            name: s.to_string(),
                            group: "props",
                            span: Span::new(base + sp.start, base + sp.end),
                            is_public_jsdoc: false,
                            deep_children: Vec::new(),
                        });
                    }
                }
            }
            Expression::ObjectExpression(obj) => {
                for prop in &obj.properties {
                    if let ObjectPropertyKind::ObjectProperty(p) = prop
                        && let Some(s) = prop_static_name(&p.key)
                    {
                        let sp = p.key.span();
                        out.push(DeclaredComponentProp {
                            name: s.to_string(),
                            group: "props",
                            span: Span::new(base + sp.start, base + sp.end),
                            is_public_jsdoc: false,
                            deep_children: Vec::new(),
                        });
                    }
                }
            }
            _ => {}
        }
    } else if let Some(ta) = &call.type_arguments
        && let Some(TSType::TSTypeLiteral(lit)) = ta.params.first()
    {
        for m in &lit.members {
            if let TSSignature::TSPropertySignature(ps) = m {
                let is_never = ps
                    .type_annotation
                    .as_ref()
                    .is_some_and(|ta| matches!(ta.type_annotation, TSType::TSNeverKeyword(_)));
                if !is_never && let Some(s) = prop_static_name(&ps.key) {
                    let sp = ps.key.span();
                    out.push(DeclaredComponentProp {
                        name: s.to_string(),
                        group: "props",
                        span: Span::new(base + sp.start, base + sp.end),
                        is_public_jsdoc: false,
                        deep_children: Vec::new(),
                    });
                }
            }
        }
    }
}

fn extract_define_model_name(expr: &Expression<'_>) -> Option<String> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return None;
    };
    if !matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineModel")
    {
        return None;
    }
    let name = call
        .arguments
        .first()
        .and_then(Argument::as_expression)
        .and_then(string_literal_value)
        .unwrap_or("modelValue");
    Some(name.to_string())
}

fn extract_define_model_decl(expr: &Expression<'_>, base: u32) -> Option<(String, Span)> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return None;
    };
    if !matches!(unwrap_parens(&call.callee), Expression::Identifier(id) if id.name == "defineModel")
    {
        return None;
    }
    if let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
        && let Some(name) = string_literal_value(arg)
    {
        let s = arg.span();
        return Some((name.to_string(), Span::new(base + s.start, base + s.end)));
    }
    Some(("modelValue".to_string(), Span::new(base + call.span.start, base + call.span.end)))
}

fn extract_options_prop_names(obj: &ObjectExpression<'_>) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop
            && prop_static_name(&p.key) == Some("props")
        {
            match unwrap_parens(&p.value) {
                Expression::ArrayExpression(arr) => {
                    for el in &arr.elements {
                        if let Some(e) = el.as_expression()
                            && let Some(s) = string_literal_value(e)
                        {
                            out.insert(s.to_string());
                        }
                    }
                }
                Expression::ObjectExpression(po) => {
                    for pp in &po.properties {
                        if let ObjectPropertyKind::ObjectProperty(prop_def) = pp
                            && let Some(s) = prop_static_name(&prop_def.key)
                        {
                            out.insert(s.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn collect_vue_obj_defined_props(
    obj: &ObjectExpression<'_>,
    defined: &mut FxHashSet<String>,
    has_unknown: &mut bool,
) {
    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::SpreadProperty(_) => *has_unknown = true,
            ObjectPropertyKind::ObjectProperty(p) => match prop_static_name(&p.key) {
                Some("mixins" | "extends") => *has_unknown = true,
                Some("props" | "inject") => match unwrap_parens(&p.value) {
                    Expression::ArrayExpression(arr) => {
                        for el in &arr.elements {
                            if let Some(e) = el.as_expression()
                                && let Some(s) = string_literal_value(e)
                            {
                                defined.insert(s.to_string());
                            } else {
                                *has_unknown = true;
                            }
                        }
                    }
                    Expression::ObjectExpression(inner) => {
                        collect_obj_keys(inner, defined, has_unknown);
                    }
                    _ => *has_unknown = true,
                },
                Some("computed" | "methods") => {
                    if let Expression::ObjectExpression(inner) = unwrap_parens(&p.value) {
                        for ip in &inner.properties {
                            match ip {
                                ObjectPropertyKind::SpreadProperty(sp) => {
                                    if !collect_store_helper_keys(&sp.argument, defined) {
                                        *has_unknown = true;
                                    }
                                }
                                ObjectPropertyKind::ObjectProperty(op) => {
                                    if let Some(n) = prop_static_name(&op.key) {
                                        defined.insert(n.to_string());
                                    }
                                }
                                ObjectPropertyKind::MethodProperty(mp) => {
                                    if let Some(n) = prop_static_name(&mp.key) {
                                        defined.insert(n.to_string());
                                    }
                                }
                            }
                        }
                    } else if !collect_store_helper_keys(&p.value, defined) {
                        *has_unknown = true;
                    }
                }
                Some("data" | "asyncData" | "setup") => {
                    if let Some(ret_obj) = extract_returned_object_from_fn(&p.value) {
                        collect_obj_keys(ret_obj, defined, has_unknown);
                    }
                }
                _ => {}
            },
            ObjectPropertyKind::MethodProperty(m)
                if matches!(prop_static_name(&m.key), Some("data" | "asyncData" | "setup")) =>
            {
                if let Some(body) = &m.value.body {
                    for stmt in &body.statements {
                        if let Statement::ReturnStatement(r) = stmt
                            && let Some(arg) = &r.argument
                            && let Expression::ObjectExpression(ret_obj) = unwrap_parens(arg)
                        {
                            collect_obj_keys(ret_obj, defined, has_unknown);
                        }
                    }
                }
            }
            ObjectPropertyKind::MethodProperty(_) => {}
        }
    }
}

fn collect_obj_keys(
    obj: &ObjectExpression<'_>,
    defined: &mut FxHashSet<String>,
    has_unknown: &mut bool,
) {
    for p in &obj.properties {
        match p {
            ObjectPropertyKind::SpreadProperty(_) => *has_unknown = true,
            ObjectPropertyKind::ObjectProperty(op) => {
                if let Some(n) = prop_static_name(&op.key) {
                    defined.insert(n.to_string());
                }
            }
            ObjectPropertyKind::MethodProperty(mp) => {
                if let Some(n) = prop_static_name(&mp.key) {
                    defined.insert(n.to_string());
                }
            }
        }
    }
}

fn collect_store_helper_keys(expr: &Expression<'_>, defined: &mut FxHashSet<String>) -> bool {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return false;
    };
    let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
        return false;
    };
    if !matches!(
        id.name.as_str(),
        "mapState" | "mapGetters" | "mapWritableState" | "mapMutations" | "mapActions"
    ) {
        return false;
    }
    let arg = if call.arguments.len() == 2 {
        call.arguments[1].as_expression()
    } else {
        call.arguments.first().and_then(Argument::as_expression)
    };
    let Some(arg) = arg else {
        return false;
    };
    match unwrap_parens(arg) {
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                if let Some(e) = el.as_expression()
                    && let Some(s) = string_literal_value(e)
                {
                    defined.insert(s.to_string());
                }
            }
            true
        }
        Expression::ObjectExpression(obj) => {
            for p in &obj.properties {
                if let ObjectPropertyKind::ObjectProperty(op) = p
                    && let Some(n) = prop_static_name(&op.key)
                {
                    defined.insert(n.to_string());
                }
            }
            true
        }
        _ => false,
    }
}

fn extract_returned_object_from_fn<'a>(expr: &'a Expression<'a>) -> Option<&'a ObjectExpression<'a>> {
    match unwrap_parens(expr) {
        Expression::ObjectExpression(o) => Some(o),
        Expression::ArrowFunctionExpression(a) => {
            if let Some(e) = a.get_expression()
                && let Expression::ObjectExpression(o) = unwrap_parens(e)
            {
                return Some(o);
            }
            if let ArrowFunctionBody::FunctionBody(b) = &a.body {
                for stmt in &b.statements {
                    if let Statement::ReturnStatement(r) = stmt
                        && let Some(arg) = &r.argument
                        && let Expression::ObjectExpression(o) = unwrap_parens(arg)
                    {
                        return Some(o);
                    }
                }
            }
            None
        }
        Expression::FunctionExpression(f) => {
            if let Some(b) = &f.body {
                for stmt in &b.statements {
                    if let Statement::ReturnStatement(r) = stmt
                        && let Some(arg) = &r.argument
                        && let Expression::ObjectExpression(o) = unwrap_parens(arg)
                    {
                        return Some(o);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_options_declared_props(
    obj: &ObjectExpression<'_>,
    script_src: &str,
    base: u32,
    opts: &NoUnusedPropertiesOptions,
) -> Vec<DeclaredComponentProp> {
    let mut out = Vec::new();
    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::ObjectProperty(p) => {
                let Some(group) = prop_static_name(&p.key) else {
                    continue;
                };
                if !opts.groups.contains(group) {
                    continue;
                }
                let group_static: &'static str = match group {
                    "props" => "props",
                    "data" => "data",
                    "asyncData" => "asyncData",
                    "computed" => "computed",
                    "methods" => "methods",
                    "setup" => "setup",
                    "inject" => "inject",
                    _ => continue,
                };
                match group_static {
                    "props" | "inject" => match unwrap_parens(&p.value) {
                        Expression::ArrayExpression(arr) => {
                            for el in &arr.elements {
                                if let Some(e) = el.as_expression()
                                    && let Some(s) = string_literal_value(e)
                                {
                                    let sp = e.span();
                                    out.push(DeclaredComponentProp {
                                        name: s.to_string(),
                                        group: group_static,
                                        span: Span::new(base + sp.start, base + sp.end),
                                        is_public_jsdoc: false,
                                        deep_children: Vec::new(),
                                    });
                                }
                            }
                        }
                        Expression::ObjectExpression(inner) => {
                            push_obj_decls(inner, group_static, script_src, base, false, &mut out);
                        }
                        _ => {}
                    },
                    "computed" | "methods" => {
                        if let Expression::ObjectExpression(inner) = unwrap_parens(&p.value) {
                            push_obj_decls(inner, group_static, script_src, base, false, &mut out);
                        }
                    }
                    "data" | "asyncData" | "setup" => {
                        if let Some(ret_obj) = extract_returned_object_from_fn(&p.value) {
                            push_obj_decls(
                                ret_obj,
                                group_static,
                                script_src,
                                base,
                                opts.deep_data && matches!(group_static, "data" | "asyncData"),
                                &mut out,
                            );
                        }
                    }
                    _ => {}
                }
            }
            ObjectPropertyKind::MethodProperty(m) => {
                let group_static = match prop_static_name(&m.key) {
                    Some("data") if opts.groups.contains("data") => "data",
                    Some("asyncData") if opts.groups.contains("asyncData") => "asyncData",
                    Some("setup") if opts.groups.contains("setup") => "setup",
                    _ => continue,
                };
                if let Some(body) = &m.value.body {
                    for stmt in &body.statements {
                        if let Statement::ReturnStatement(r) = stmt
                            && let Some(arg) = &r.argument
                            && let Expression::ObjectExpression(ret_obj) = unwrap_parens(arg)
                        {
                            push_obj_decls(
                                ret_obj,
                                group_static,
                                script_src,
                                base,
                                opts.deep_data && matches!(group_static, "data" | "asyncData"),
                                &mut out,
                            );
                        }
                    }
                }
            }
            ObjectPropertyKind::SpreadProperty(_) => {}
        }
    }
    out
}

fn push_obj_decls(
    obj: &ObjectExpression<'_>,
    group: &'static str,
    script_src: &str,
    base: u32,
    collect_deep: bool,
    out: &mut Vec<DeclaredComponentProp>,
) {
    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::ObjectProperty(p) => {
                if let Some(name) = prop_static_name(&p.key) {
                    let ks = p.key.span();
                    let is_public_jsdoc = has_public_jsdoc_before(script_src, p.span.start as usize);
                    let mut deep_children = Vec::new();
                    if collect_deep
                        && let Expression::ObjectExpression(child_obj) = unwrap_parens(&p.value)
                    {
                        for cp in &child_obj.properties {
                            if let ObjectPropertyKind::ObjectProperty(cop) = cp
                                && let Some(cn) = prop_static_name(&cop.key)
                            {
                                let cks = cop.key.span();
                                deep_children.push((
                                    cn.to_string(),
                                    Span::new(base + cks.start, base + cks.end),
                                ));
                            }
                        }
                    }
                    out.push(DeclaredComponentProp {
                        name: name.to_string(),
                        group,
                        span: Span::new(base + ks.start, base + ks.end),
                        is_public_jsdoc,
                        deep_children,
                    });
                }
            }
            ObjectPropertyKind::MethodProperty(m) => {
                if let Some(name) = prop_static_name(&m.key) {
                    let ks = m.key.span();
                    let is_public_jsdoc = has_public_jsdoc_before(script_src, m.span.start as usize);
                    out.push(DeclaredComponentProp {
                        name: name.to_string(),
                        group,
                        span: Span::new(base + ks.start, base + ks.end),
                        is_public_jsdoc,
                        deep_children: Vec::new(),
                    });
                }
            }
            ObjectPropertyKind::SpreadProperty(_) => {}
        }
    }
}

fn has_public_jsdoc_before(src: &str, offset: usize) -> bool {
    let prefix = src[..offset.min(src.len())].trim_end();
    if !prefix.ends_with("*/") {
        return false;
    }
    let Some(start) = prefix.rfind("/**") else {
        return false;
    };
    prefix[start..].contains("@public")
}

fn collect_options_internal_uses(
    obj: &ObjectExpression<'_>,
    opts: &NoUnusedPropertiesOptions,
    used: &mut FxHashSet<String>,
    nested_used: &mut FxHashMap<String, FxHashSet<String>>,
    deep_all_used: &mut FxHashSet<String>,
    all_used: &mut bool,
    all_props_used: &mut bool,
) {
    // 1. `watch` and `expose` declarations mark referenced properties as used.
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop {
            match prop_static_name(&p.key) {
                Some("watch") => {
                    if let Expression::ObjectExpression(wo) = unwrap_parens(&p.value) {
                        for wp in &wo.properties {
                            let (k, val_opt) = match wp {
                                ObjectPropertyKind::ObjectProperty(op) => (&op.key, Some(&op.value)),
                                ObjectPropertyKind::MethodProperty(mp) => (&mp.key, None),
                                ObjectPropertyKind::SpreadProperty(_) => continue,
                            };
                            if let Some(path) = prop_static_name(k) {
                                let mut parts = path.split('.');
                                if let Some(first) = parts.next() {
                                    used.insert(first.to_string());
                                    if let Some(second) = parts.next() {
                                        nested_used
                                            .entry(first.to_string())
                                            .or_default()
                                            .insert(second.to_string());
                                    }
                                }
                            }
                            if let Some(val) = val_opt {
                                collect_watch_handler_names(val, used);
                            }
                        }
                    }
                }
                Some("expose") => {
                    if let Expression::ArrayExpression(arr) = unwrap_parens(&p.value) {
                        for el in &arr.elements {
                            if let Some(e) = el.as_expression()
                                && let Some(s) = string_literal_value(e)
                            {
                                used.insert(s.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // 2. `this.x` / `this.x.y` / `this.$props.x` / `vm.x` / `const { x } = this` / `fn(this)`
    let mut v = ThisUseVisitor {
        unknown_as_unref: opts.unknown_member_as_unreferenced,
        return_as_unref: opts.return_as_unreferenced,
        this_aliases: FxHashSet::default(),
        used,
        nested_used,
        deep_all_used,
        all_used,
    };
    v.visit_object_expression(obj);

    // 3. `setup(props)`, `render(props)`, `data(vm)`, and arrow `computed` `(vm) => vm.x` parameter uses.
    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("computed") => {
                if let Expression::ObjectExpression(co) = unwrap_parens(&p.value) {
                    for cp in &co.properties {
                        if let ObjectPropertyKind::ObjectProperty(cp_prop) = cp {
                            collect_vm_param_uses_from_expr(&cp_prop.value, opts, used, all_used);
                            if let Expression::ObjectExpression(gs) = unwrap_parens(&cp_prop.value) {
                                for gp in &gs.properties {
                                    if let ObjectPropertyKind::ObjectProperty(g) = gp
                                        && prop_static_name(&g.key) == Some("get")
                                    {
                                        collect_vm_param_uses_from_expr(&g.value, opts, used, all_used);
                                    }
                                }
                            }
                        }
                    }
                }
                continue;
            }
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("data") => {
                collect_vm_param_uses_from_expr(&p.value, opts, used, all_props_used);
                continue;
            }
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("data") => {
                collect_vm_param_uses_from_fn(&m.value.params, m.value.body.as_deref(), None, opts, used, all_props_used);
                continue;
            }
            _ => {}
        }
        let (is_props_fn, params, body, arrow_expr) = match prop {
            ObjectPropertyKind::MethodProperty(m)
                if matches!(prop_static_name(&m.key), Some("setup" | "render")) =>
            {
                (true, &m.value.params, m.value.body.as_deref(), None)
            }
            ObjectPropertyKind::ObjectProperty(p)
                if matches!(prop_static_name(&p.key), Some("setup" | "render")) =>
            {
                match unwrap_parens(&p.value) {
                    Expression::FunctionExpression(f) => (true, &f.params, f.body.as_deref(), None),
                    Expression::ArrowFunctionExpression(a) => match &a.body {
                        ArrowFunctionBody::FunctionBody(b) => {
                            (true, &a.params, Some(b.as_ref()), None)
                        }
                        _ => (true, &a.params, None, a.get_expression()),
                    },
                    _ => continue,
                }
            }
            _ => continue,
        };
        if is_props_fn {
            collect_vm_param_uses_from_fn(params, body, arrow_expr, opts, used, all_props_used);
        }
    }
}

fn collect_watch_handler_names(val: &Expression<'_>, used: &mut FxHashSet<String>) {
    if let Some(h) = string_literal_value(val) {
        used.insert(h.to_string());
    } else if let Expression::ObjectExpression(ho) = unwrap_parens(val) {
        for hp in &ho.properties {
            if let ObjectPropertyKind::ObjectProperty(hop) = hp
                && prop_static_name(&hop.key) == Some("handler")
            {
                collect_watch_handler_names(&hop.value, used);
            }
        }
    } else if let Expression::ArrayExpression(arr) = unwrap_parens(val) {
        for el in &arr.elements {
            if let Some(e) = el.as_expression() {
                collect_watch_handler_names(e, used);
            }
        }
    }
}

fn collect_vm_param_uses_from_expr(
    expr: &Expression<'_>,
    opts: &NoUnusedPropertiesOptions,
    used: &mut FxHashSet<String>,
    all_used: &mut bool,
) {
    match unwrap_parens(expr) {
        Expression::FunctionExpression(f) => {
            collect_vm_param_uses_from_fn(&f.params, f.body.as_deref(), None, opts, used, all_used);
        }
        Expression::ArrowFunctionExpression(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(b) => {
                collect_vm_param_uses_from_fn(&a.params, Some(b.as_ref()), None, opts, used, all_used);
            }
            _ => {
                collect_vm_param_uses_from_fn(
                    &a.params,
                    None,
                    a.get_expression(),
                    opts,
                    used,
                    all_used,
                );
            }
        },
        _ => {}
    }
}

fn collect_vm_param_uses_from_fn(
    params: &oxc_ast::ast::FormalParameters<'_>,
    body: Option<&oxc_ast::ast::FunctionBody<'_>>,
    arrow_expr: Option<&Expression<'_>>,
    opts: &NoUnusedPropertiesOptions,
    used: &mut FxHashSet<String>,
    all_used: &mut bool,
) {
    if let Some(first) = params.items.first() {
        match &first.pattern {
            BindingPattern::ObjectPattern(op) => {
                for bp in &op.properties {
                    if let Some(k) = prop_static_name(&bp.key) {
                        used.insert(k.to_string());
                    }
                }
                if op.rest.is_some() {
                    *all_used = true;
                }
            }
            BindingPattern::BindingIdentifier(id) => {
                if let Some(b) = body {
                    collect_obj_var_member_uses_in_body(
                        b,
                        id.name.as_str(),
                        opts.unknown_member_as_unreferenced,
                        opts.return_as_unreferenced,
                        used,
                        all_used,
                    );
                } else if let Some(expr) = arrow_expr {
                    let mut v = VarMemberVisitor {
                        var_name: id.name.as_str(),
                        unknown_as_unref: opts.unknown_member_as_unreferenced,
                        return_as_unref: opts.return_as_unreferenced,
                        used,
                        all_used,
                    };
                    v.visit_expression(expr);
                }
            }
            _ => {}
        }
    }
}

fn collect_obj_var_member_uses(
    program: &Program<'_>,
    var_name: &str,
    unknown_as_unref: bool,
    return_as_unref: bool,
    used: &mut FxHashSet<String>,
    all_used: &mut bool,
) {
    let mut v = VarMemberVisitor { var_name, unknown_as_unref, return_as_unref, used, all_used };
    v.visit_program(program);
}

fn collect_obj_var_member_uses_in_body(
    body: &oxc_ast::ast::FunctionBody<'_>,
    var_name: &str,
    unknown_as_unref: bool,
    return_as_unref: bool,
    used: &mut FxHashSet<String>,
    all_used: &mut bool,
) {
    let mut v = VarMemberVisitor { var_name, unknown_as_unref, return_as_unref, used, all_used };
    v.visit_function_body(body);
}

struct VarMemberVisitor<'a> {
    var_name: &'a str,
    unknown_as_unref: bool,
    return_as_unref: bool,
    used: &'a mut FxHashSet<String>,
    all_used: &'a mut bool,
}

impl<'a> Visit<'a> for VarMemberVisitor<'_> {
    fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
        if matches!(unwrap_parens(&m.object), Expression::Identifier(id) if id.name == self.var_name)
        {
            self.used.insert(m.property.name.as_str().to_string());
        }
        walk::walk_static_member_expression(self, m);
    }

    fn visit_computed_member_expression(
        &mut self,
        m: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        if matches!(unwrap_parens(&m.object), Expression::Identifier(id) if id.name == self.var_name)
        {
            if let Some(s) = string_literal_value(&m.expression) {
                self.used.insert(s.to_string());
            } else if !self.unknown_as_unref {
                *self.all_used = true;
            }
        }
        walk::walk_computed_member_expression(self, m);
    }

    fn visit_variable_declarator(&mut self, d: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &d.init
            && matches!(unwrap_parens(init), Expression::Identifier(id) if id.name == self.var_name)
            && let BindingPattern::ObjectPattern(op) = &d.id
        {
            for bp in &op.properties {
                if let Some(k) = prop_static_name(&bp.key) {
                    self.used.insert(k.to_string());
                }
            }
            if op.rest.is_some() && !self.unknown_as_unref {
                *self.all_used = true;
            }
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        for arg in &call.arguments {
            if let Some(Expression::Identifier(id)) = arg.as_expression().map(unwrap_parens)
                && id.name == self.var_name
            {
                *self.all_used = true;
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_return_statement(&mut self, ret: &ReturnStatement<'a>) {
        if !self.return_as_unref
            && let Some(Expression::Identifier(id)) = ret.argument.as_ref().map(unwrap_parens)
            && id.name == self.var_name
        {
            *self.all_used = true;
        }
        walk::walk_return_statement(self, ret);
    }
}

fn collect_template_vm_refs(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    out: &mut Vec<TemplatePropRef>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                collect_js_vm_refs(Interpolation::expression(node.span), source, scopes, out);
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
                                collect_js_vm_refs(
                                    HtmlSpan::new(arg.span.start + 1, arg.span.end - 1),
                                    source,
                                    scopes,
                                    out,
                                );
                            }
                        }
                        if let Some(val) = attr.value {
                            let canon = canonical_directive_name(dir.name.slice(source));
                            if canon == "for" {
                                if let Some((_, rhs)) = split_v_for_raw(val.span.slice(source)) {
                                    let rel = rhs.as_ptr() as usize
                                        - val.span.slice(source).as_ptr() as usize;
                                    collect_js_vm_refs(
                                        HtmlSpan::new(
                                            val.span.start + u32::try_from(rel).unwrap_or(0),
                                            val.span.start
                                                + u32::try_from(rel + rhs.len()).unwrap_or(0),
                                        ),
                                        source,
                                        &scopes[..scopes.len().saturating_sub(usize::from(pushed))],
                                        out,
                                    );
                                }
                            } else if canon != "slot" {
                                collect_js_vm_refs(val.span, source, scopes, out);
                            }
                        }
                    }
                }
                collect_template_vm_refs(root, id, source, scopes, out);
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

fn collect_js_vm_refs(
    span: HtmlSpan,
    source: &str,
    scopes: &[FxHashSet<String>],
    out: &mut Vec<TemplatePropRef>,
) {
    struct RefVisitor<'a> {
        base: u32,
        scopes: &'a [FxHashSet<String>],
        local_fn_params: Vec<FxHashSet<String>>,
        out: &'a mut Vec<TemplatePropRef>,
    }
    impl<'a> Visit<'a> for RefVisitor<'_> {
        fn visit_arrow_function_expression(&mut self, a: &ArrowFunctionExpression<'a>) {
            let mut params = FxHashSet::default();
            for p in &a.params.items {
                collect_binding_names(&p.pattern, &mut params);
            }
            self.local_fn_params.push(params);
            walk::walk_arrow_function_expression(self, a);
            self.local_fn_params.pop();
        }
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            let name = id.name.as_str();
            if self.scopes.iter().any(|s| s.contains(name))
                || self.local_fn_params.iter().any(|s| s.contains(name))
            {
                return;
            }
            self.out.push(TemplatePropRef {
                name: name.to_string(),
                span: Span::new(self.base + id.span.start, self.base + id.span.end),
            });
        }
    }

    let raw = span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        let mut v = RefVisitor { base, scopes, local_fn_params: Vec::new(), out };
        v.visit_expression(&expr);
    }
}

#[expect(clippy::too_many_arguments)]
fn collect_template_used_props(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scopes: &mut Vec<FxHashSet<String>>,
    used: &mut FxHashSet<String>,
    nested: &mut FxHashMap<String, FxHashSet<String>>,
    whole_used: &mut FxHashSet<String>,
    ref_names: &mut FxHashSet<String>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                collect_js_used_and_nested(
                    Interpolation::expression(node.span).slice(source),
                    scopes,
                    used,
                    nested,
                    whole_used,
                );
            }
            NodeKind::Element(el) => {
                if has_v_pre(el, source) {
                    continue;
                }
                if let Some(ref_attr) = get_plain_attr(el, source, "ref")
                    && let Some(val) = ref_attr.value
                {
                    ref_names.insert(val.span.slice(source).to_string());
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
                                collect_js_used_and_nested(
                                    &raw[1..raw.len() - 1],
                                    scopes,
                                    used,
                                    nested,
                                    whole_used,
                                );
                            }
                        }
                        if let Some(val) = attr.value {
                            let canon = canonical_directive_name(dir.name.slice(source));
                            if canon == "for" {
                                if let Some((_, rhs)) = split_v_for_raw(val.span.slice(source)) {
                                    collect_js_used_and_nested(
                                        rhs,
                                        &scopes[..scopes.len().saturating_sub(usize::from(pushed))],
                                        used,
                                        nested,
                                        whole_used,
                                    );
                                }
                            } else if canon != "slot" {
                                collect_js_used_and_nested(
                                    val.span.slice(source),
                                    scopes,
                                    used,
                                    nested,
                                    whole_used,
                                );
                            }
                        }
                    }
                }
                collect_template_used_props(
                    root,
                    id,
                    source,
                    scopes,
                    used,
                    nested,
                    whole_used,
                    ref_names,
                );
                if pushed {
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

fn collect_js_used_and_nested(
    raw: &str,
    scopes: &[FxHashSet<String>],
    used: &mut FxHashSet<String>,
    nested: &mut FxHashMap<String, FxHashSet<String>>,
    whole_used: &mut FxHashSet<String>,
) {
    struct NestedCollector<'a> {
        scopes: &'a [FxHashSet<String>],
        used: &'a mut FxHashSet<String>,
        nested: &'a mut FxHashMap<String, FxHashSet<String>>,
        whole_used: &'a mut FxHashSet<String>,
    }
    impl<'a> Visit<'a> for NestedCollector<'_> {
        fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&m.object)
                && !self.scopes.iter().any(|s| s.contains(id.name.as_str()))
            {
                self.nested
                    .entry(id.name.as_str().to_string())
                    .or_default()
                    .insert(m.property.name.as_str().to_string());
            } else if matches!(unwrap_parens(&m.object), Expression::ThisExpression(_)) {
                self.used.insert(m.property.name.as_str().to_string());
            }
            walk::walk_static_member_expression(self, m);
        }

        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            for arg in &call.arguments {
                if let Some(Expression::Identifier(id)) = arg.as_expression().map(unwrap_parens)
                    && !self.scopes.iter().any(|s| s.contains(id.name.as_str()))
                {
                    self.whole_used.insert(id.name.as_str().to_string());
                }
            }
            walk::walk_call_expression(self, call);
        }

        fn visit_spread_element(&mut self, sp: &oxc_ast::ast::SpreadElement<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&sp.argument)
                && !self.scopes.iter().any(|s| s.contains(id.name.as_str()))
            {
                self.whole_used.insert(id.name.as_str().to_string());
            }
            walk::walk_spread_element(self, sp);
        }
    }

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        if let Expression::Identifier(id) = unwrap_parens(&expr)
            && !scopes.iter().any(|s| s.contains(id.name.as_str()))
        {
            whole_used.insert(id.name.as_str().to_string());
        }
        for name in collect_referenced_identifiers(&expr) {
            if !scopes.iter().any(|s| s.contains(&name)) {
                used.insert(name);
            }
        }
        let mut nc = NestedCollector { scopes, used, nested, whole_used };
        nc.visit_expression(&expr);
    }
}

fn collect_style_v_bind_refs(content: &str, base: u32, out: &mut Vec<TemplatePropRef>) {
    struct StyleRefVisitor<'a> {
        base: u32,
        out: &'a mut Vec<TemplatePropRef>,
    }
    impl<'a> Visit<'a> for StyleRefVisitor<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            self.out.push(TemplatePropRef {
                name: id.name.as_str().to_string(),
                span: Span::new(self.base + id.span.start, self.base + id.span.end),
            });
        }
    }

    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"v-bind(") {
            let start = i + "v-bind(".len();
            if let Some(close_rel) = content[start..].find(')') {
                let raw = content[start..start + close_rel].trim();
                let rel = raw.as_ptr() as usize - content.as_ptr() as usize;
                let (expr_str, expr_off) = if raw.len() >= 2
                    && ((raw.starts_with('\'') && raw.ends_with('\''))
                        || (raw.starts_with('"') && raw.ends_with('"')))
                {
                    (&raw[1..raw.len() - 1], rel + 1)
                } else {
                    (raw, rel)
                };
                let allocator = Allocator::default();
                if let Ok(expr) = parse_expression(&allocator, expr_str) {
                    let expr_base = base + u32::try_from(expr_off).unwrap_or(0);
                    let mut sv = StyleRefVisitor { base: expr_base, out };
                    sv.visit_expression(&expr);
                }
                i = start + close_rel + 1;
                continue;
            }
        }
        i += 1;
    }
}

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

struct ThisUseVisitor<'a> {
    unknown_as_unref: bool,
    return_as_unref: bool,
    this_aliases: FxHashSet<String>,
    used: &'a mut FxHashSet<String>,
    nested_used: &'a mut FxHashMap<String, FxHashSet<String>>,
    deep_all_used: &'a mut FxHashSet<String>,
    all_used: &'a mut bool,
}

impl ThisUseVisitor<'_> {
    fn is_this_or_alias(&self, expr: &Expression<'_>) -> bool {
        match unwrap_parens(expr) {
            Expression::ThisExpression(_) => true,
            Expression::Identifier(id) => self.this_aliases.contains(id.name.as_str()),
            _ => false,
        }
    }

    fn is_this_props_or_data(&self, expr: &Expression<'_>) -> bool {
        match unwrap_parens(expr) {
            Expression::StaticMemberExpression(m) => {
                matches!(m.property.name.as_str(), "$props" | "$data")
                    && self.is_this_or_alias(&m.object)
            }
            _ => false,
        }
    }

    fn mark_direct_this_member_deep_used(&mut self, expr: &Expression<'_>) {
        if let Expression::StaticMemberExpression(m) = unwrap_parens(expr)
            && self.is_this_or_alias(&m.object)
        {
            self.deep_all_used.insert(m.property.name.as_str().to_string());
        }
    }
}

impl<'a> Visit<'a> for ThisUseVisitor<'_> {
    fn visit_static_member_expression(&mut self, m: &StaticMemberExpression<'a>) {
        if self.is_this_or_alias(&m.object) || self.is_this_props_or_data(&m.object) {
            self.used.insert(m.property.name.as_str().to_string());
        } else if let Expression::StaticMemberExpression(inner) = unwrap_parens(&m.object)
            && self.is_this_or_alias(&inner.object)
        {
            self.used.insert(inner.property.name.as_str().to_string());
            self.nested_used
                .entry(inner.property.name.as_str().to_string())
                .or_default()
                .insert(m.property.name.as_str().to_string());
        }
        walk::walk_static_member_expression(self, m);
    }

    fn visit_computed_member_expression(
        &mut self,
        m: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        if self.is_this_or_alias(&m.object) || self.is_this_props_or_data(&m.object) {
            if let Some(s) = string_literal_value(&m.expression) {
                self.used.insert(s.to_string());
            } else if !self.unknown_as_unref {
                *self.all_used = true;
            }
        }
        walk::walk_computed_member_expression(self, m);
    }

    fn visit_variable_declarator(&mut self, d: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &d.init
            && (self.is_this_or_alias(init) || self.is_this_props_or_data(init))
        {
            match &d.id {
                BindingPattern::BindingIdentifier(id) if self.is_this_or_alias(init) => {
                    self.this_aliases.insert(id.name.as_str().to_string());
                }
                BindingPattern::ObjectPattern(op) => {
                    for bp in &op.properties {
                        if let Some(k) = prop_static_name(&bp.key) {
                            self.used.insert(k.to_string());
                        }
                    }
                    if op.rest.is_some() && !self.unknown_as_unref {
                        *self.all_used = true;
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        if (self.is_this_or_alias(&expr.right) || self.is_this_props_or_data(&expr.right))
            && let AssignmentTarget::ObjectAssignmentTarget(op) = &expr.left
        {
            for prop in &op.properties {
                match prop {
                    oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                        id,
                    ) => {
                        self.used.insert(id.binding.name.as_str().to_string());
                    }
                    oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                        if let Some(k) = prop_static_name(&p.name) {
                            self.used.insert(k.to_string());
                        }
                    }
                }
            }
            if op.rest.is_some() && !self.unknown_as_unref {
                *self.all_used = true;
            }
        }
        walk::walk_assignment_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        for arg in &call.arguments {
            if let Some(e) = arg.as_expression() {
                if self.is_this_or_alias(e) && !self.unknown_as_unref {
                    *self.all_used = true;
                }
                self.mark_direct_this_member_deep_used(e);
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_return_statement(&mut self, ret: &ReturnStatement<'a>) {
        if let Some(arg) = &ret.argument
            && !self.return_as_unref
        {
            if self.is_this_or_alias(arg) && !self.unknown_as_unref {
                *self.all_used = true;
            }
            self.mark_direct_this_member_deep_used(arg);
        }
        walk::walk_return_statement(self, ret);
    }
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
