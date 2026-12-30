//! Deprecated Vue 2/3 template rules:
//! - `vue/no-deprecated-filter`
//! - `vue/no-deprecated-functional-template`
//! - `vue/no-deprecated-html-element-is`
//! - `vue/no-deprecated-inline-template`
//! - `vue/no-deprecated-router-link-tag-prop`
//! - `vue/no-deprecated-scope-attribute`
//! - `vue/no-deprecated-slot-attribute`
//! - `vue/no-deprecated-slot-scope-attribute`
//! - `vue/no-deprecated-v-bind-sync`
//! - `vue/no-deprecated-v-is`
//! - `vue/no-deprecated-v-on-native-modifier`
//! - `vue/no-deprecated-v-on-number-modifiers`

use oxc_allocator::Allocator;
use oxc_ast::ast::Expression;
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, Interpolation, NodeId, NodeKind, Quote, Root},
};
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Edit, Finding,
    casing::{kebab_case, pascal_case},
    expr::{
        collect_expression_references, extract_v_for_binding_names, js_tokens_equal,
        parse_expression, split_v_for_raw, unwrap_parens,
    },
    regex_match::PatternMatcher,
    sfc::{
        SfcDocument, get_bind_directive, get_directive, get_plain_attr, has_v_pre,
        is_custom_component,
    },
    tags::is_platform_tag,
};

pub const RULE_NO_DEPRECATED_FILTER: &str = "vue/no-deprecated-filter";
pub const RULE_NO_DEPRECATED_FUNCTIONAL_TEMPLATE: &str = "vue/no-deprecated-functional-template";
pub const RULE_NO_DEPRECATED_HTML_ELEMENT_IS: &str = "vue/no-deprecated-html-element-is";
pub const RULE_NO_DEPRECATED_INLINE_TEMPLATE: &str = "vue/no-deprecated-inline-template";
pub const RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP: &str = "vue/no-deprecated-router-link-tag-prop";
pub const RULE_NO_DEPRECATED_SCOPE_ATTRIBUTE: &str = "vue/no-deprecated-scope-attribute";
pub const RULE_NO_DEPRECATED_SLOT_ATTRIBUTE: &str = "vue/no-deprecated-slot-attribute";
pub const RULE_NO_DEPRECATED_SLOT_SCOPE_ATTRIBUTE: &str = "vue/no-deprecated-slot-scope-attribute";
pub const RULE_NO_DEPRECATED_V_BIND_SYNC: &str = "vue/no-deprecated-v-bind-sync";
pub const RULE_NO_DEPRECATED_V_IS: &str = "vue/no-deprecated-v-is";
pub const RULE_NO_DEPRECATED_V_ON_NATIVE_MODIFIER: &str = "vue/no-deprecated-v-on-native-modifier";
pub const RULE_NO_DEPRECATED_V_ON_NUMBER_MODIFIERS: &str =
    "vue/no-deprecated-v-on-number-modifiers";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawRouterLinkOptions {
    components: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct NoDeprecatedRouterLinkTagPropOptions {
    pub components: FxHashSet<String>,
}

impl Default for NoDeprecatedRouterLinkTagPropOptions {
    fn default() -> Self {
        Self::from_names(&["RouterLink".to_string()])
    }
}

impl NoDeprecatedRouterLinkTagPropOptions {
    fn from_names(names: &[String]) -> Self {
        let mut components = FxHashSet::default();
        for name in names {
            components.insert(kebab_case(name));
            components.insert(pascal_case(name));
        }
        Self { components }
    }

    /// Parse ESLint options `[{ components?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawRouterLinkOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        match parsed.components {
            Some(list) if list.is_empty() => {
                Err("`components` must contain at least one item.".to_string())
            }
            Some(list) => Ok(Self::from_names(&list)),
            None => Ok(Self::default()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawNoDeprecatedSlotOptions {
    ignore: Vec<String>,
    ignore_parents: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoDeprecatedSlotAttributeOptions {
    pub ignore: PatternMatcher,
    pub ignore_parents: PatternMatcher,
}

impl NoDeprecatedSlotAttributeOptions {
    /// Parse ESLint options `[{ ignore?: string[], ignoreParents?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoDeprecatedSlotOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let ignore = PatternMatcher::compile(&parsed.ignore)?;
        let ignore_parents = PatternMatcher::compile(&parsed.ignore_parents)?;
        Ok(Self { ignore, ignore_parents })
    }
}

#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    clippy::struct_field_names,
    reason = "one enable field per deprecated template rule"
)]
pub struct DeprecatedTemplateConfig {
    pub no_deprecated_filter: bool,
    pub no_deprecated_functional_template: bool,
    pub no_deprecated_html_element_is: bool,
    pub no_deprecated_inline_template: bool,
    pub no_deprecated_router_link_tag_prop: Option<NoDeprecatedRouterLinkTagPropOptions>,
    pub no_deprecated_scope_attribute: bool,
    pub no_deprecated_slot_attribute: Option<NoDeprecatedSlotAttributeOptions>,
    pub no_deprecated_slot_scope_attribute: bool,
    pub no_deprecated_v_bind_sync: bool,
    pub no_deprecated_v_is: bool,
    pub no_deprecated_v_on_native_modifier: bool,
    pub no_deprecated_v_on_number_modifiers: bool,
}

impl DeprecatedTemplateConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_deprecated_filter
            || self.no_deprecated_functional_template
            || self.no_deprecated_html_element_is
            || self.no_deprecated_inline_template
            || self.no_deprecated_router_link_tag_prop.is_some()
            || self.no_deprecated_scope_attribute
            || self.no_deprecated_slot_attribute.is_some()
            || self.no_deprecated_slot_scope_attribute
            || self.no_deprecated_v_bind_sync
            || self.no_deprecated_v_is
            || self.no_deprecated_v_on_native_modifier
            || self.no_deprecated_v_on_number_modifiers
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &DeprecatedTemplateConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
        return;
    }
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };

    if config.no_deprecated_functional_template
        && let NodeKind::Element(tmpl_el) = &root[template_id].kind
        && let Some(func_attr) = get_plain_attr(tmpl_el, doc.source, "functional")
    {
        let span = func_attr.span();
        out.push(Finding {
            rule: RULE_NO_DEPRECATED_FUNCTIONAL_TEMPLATE,
            message: "The `functional` template is deprecated.".to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }

    walk_children(root, template_id, template_id, doc.source, config, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    template_id: NodeId,
    source: &str,
    config: &DeprecatedTemplateConfig,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) if config.no_deprecated_filter => {
                let expr_span = Interpolation::expression(node.span);
                check_filter_expression(expr_span, source, out);
            }
            NodeKind::Element(element) => {
                if has_v_pre(element, source) {
                    continue;
                }
                check_element(root, id, parent, template_id, element, node.span, source, config, out);
                walk_children(root, id, template_id, source, config, out);
            }
            _ => {}
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "keeps single-pass element check flat")]
fn check_element(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    template_id: NodeId,
    element: &Element<'_>,
    element_span: Span,
    source: &str,
    config: &DeprecatedTemplateConfig,
    out: &mut Vec<Finding>,
) {
    let raw_name = element.name.slice(source);

    if let Some(opts) = &config.no_deprecated_router_link_tag_prop
        && opts.components.contains(raw_name)
    {
        let tag_key_span = if let Some(attr) = get_plain_attr(element, source, "tag") {
            Some(attr.name)
        } else if let Some(dir_attr) = get_bind_directive(element, source, "tag")
            && let AttributeKind::Vue(dir) = &dir_attr.kind
            && let Some(arg) = dir.argument
            && !arg.dynamic
        {
            Some(arg.span)
        } else {
            None
        };
        if let Some(span) = tag_key_span {
            out.push(Finding {
                rule: RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP,
                message: format!(
                    "'tag' property on '{raw_name}' component is deprecated. Use scoped slots instead."
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }

    for attr in &element.attributes {
        match &attr.kind {
            AttributeKind::Plain => {
                let attr_name = attr.name.slice(source);
                if config.no_deprecated_inline_template && attr_name == "inline-template" {
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_INLINE_TEMPLATE,
                        message: "`inline-template` is deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                }

                if config.no_deprecated_html_element_is
                    && attr_name == "is"
                    && is_platform_tag(raw_name)
                    && !attr
                        .value
                        .is_some_and(|val| val.span.slice(source).starts_with("vue:"))
                {
                    let span = attr.span();
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_HTML_ELEMENT_IS,
                        message: "The `is` attribute on HTML elements is deprecated.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }

                if config.no_deprecated_scope_attribute
                    && element.key == "template"
                    && attr_name == "scope"
                {
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_SCOPE_ATTRIBUTE,
                        message: "`scope` attributes are deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: vec![Edit {
                            start: attr.name.start,
                            end: attr.name.end,
                            text: "slot-scope".to_string(),
                        }],
                    });
                }

                if let Some(opts) = &config.no_deprecated_slot_attribute
                    && attr_name == "slot"
                    && !is_slot_ignored(root, parent, template_id, raw_name, source, opts)
                {
                    let edits =
                        if can_convert_from_plain_slot(root, id, parent, template_id, element, attr, source) {
                            build_slot_to_v_slot_edits(
                                element,
                                element_span,
                                attr,
                                attr.value.map(|v| v.span.slice(source)),
                                false,
                                source,
                            )
                        } else {
                            Vec::new()
                        };
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_SLOT_ATTRIBUTE,
                        message: "`slot` attributes are deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits,
                    });
                }

                if config.no_deprecated_slot_scope_attribute && attr_name == "slot-scope" {
                    let edits = if can_convert_slot_scope(root, id, parent, template_id, element, source) {
                        build_slot_scope_to_v_slot_edits(element, element_span, attr, source)
                    } else {
                        Vec::new()
                    };
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_SLOT_SCOPE_ATTRIBUTE,
                        message: "`slot-scope` attributes are deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits,
                    });
                }
            }
            AttributeKind::Vue(dir) => {
                let dir_name = dir.name.slice(source);

                if config.no_deprecated_filter
                    && matches!(dir_name, "bind" | ":" | ".")
                    && let Some(val) = attr.value
                {
                    check_filter_expression(val.span, source, out);
                }

                if config.no_deprecated_html_element_is
                    && matches!(dir_name, "bind" | ":" | ".")
                    && dir
                        .argument
                        .is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == "is")
                    && is_platform_tag(raw_name)
                {
                    let span = attr.span();
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_HTML_ELEMENT_IS,
                        message: "The `is` attribute on HTML elements is deprecated.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }

                if let Some(opts) = &config.no_deprecated_slot_attribute
                    && matches!(dir_name, "bind" | ":" | ".")
                    && dir
                        .argument
                        .is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == "slot")
                    && !is_slot_ignored(root, parent, template_id, raw_name, source, opts)
                {
                    let edits =
                        if can_convert_from_bind_slot(root, id, parent, template_id, element, attr, source) {
                            // Vue 3.4 same-name shorthand `<template :slot>` expands to `:slot="slot"`.
                            let slot_expr = Some(
                                attr.value.map_or("slot", |v| v.span.slice(source).trim()),
                            );
                            build_slot_to_v_slot_edits(
                                element,
                                element_span,
                                attr,
                                slot_expr,
                                true,
                                source,
                            )
                        } else {
                            Vec::new()
                        };
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_SLOT_ATTRIBUTE,
                        message: "`slot` attributes are deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits,
                    });
                }

                if config.no_deprecated_v_bind_sync
                    && matches!(dir_name, "bind" | ":" | ".")
                    && dir.modifiers.iter().any(|m| m.slice(source) == "sync")
                {
                    let span = attr.span();
                    let edits = if dir.modifiers.len() == 1
                        && let Some(arg) = dir.argument
                    {
                        vec![Edit {
                            start: attr.name.start,
                            end: attr.name.end,
                            text: format!("v-model:{}", arg.span.slice(source)),
                        }]
                    } else {
                        Vec::new()
                    };
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_V_BIND_SYNC,
                        message: "'.sync' modifier on 'v-bind' directive is deprecated. Use 'v-model:propName' instead.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits,
                    });
                }

                if config.no_deprecated_v_is && dir_name == "is" {
                    out.push(Finding {
                        rule: RULE_NO_DEPRECATED_V_IS,
                        message: "`v-is` directive is deprecated.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                }

                if config.no_deprecated_v_on_native_modifier && matches!(dir_name, "on" | "@") {
                    for &modifier in &dir.modifiers {
                        if modifier.slice(source) == "native" {
                            out.push(Finding {
                                rule: RULE_NO_DEPRECATED_V_ON_NATIVE_MODIFIER,
                                message: "'.native' modifier on 'v-on' directive is deprecated."
                                    .to_string(),
                                start: modifier.start,
                                end: modifier.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                }

                if config.no_deprecated_v_on_number_modifiers && matches!(dir_name, "on" | "@") {
                    for &modifier in &dir.modifiers {
                        let m_str = modifier.slice(source);
                        if let Ok(code) = m_str.parse::<i64>() {
                            if !(0..=9).contains(&code) {
                                let edits = keycode_to_key(code).map_or_default(|key| {
                                    vec![Edit {
                                        start: modifier.start,
                                        end: modifier.end,
                                        text: key.to_string(),
                                    }]
                                });
                                out.push(Finding {
                                    rule: RULE_NO_DEPRECATED_V_ON_NUMBER_MODIFIERS,
                                    message: "'KeyboardEvent.keyCode' modifier on 'v-on' directive is deprecated. Use 'KeyboardEvent.key' instead.".to_string(),
                                    start: modifier.start,
                                    end: modifier.end,
                                    edits,
                                });
                            }
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Detect Vue 2 filter pipe syntax (`expr | filter`) matching `vue-eslint-parser`'s `splitFilters`.
fn check_filter_expression(span: Span, source: &str, out: &mut Vec<Finding>) {
    let raw = span.slice(source);
    let parts = split_vue_filters(raw);
    if parts.len() <= 1 {
        return;
    }
    let main_code = parts[0];
    let allocator = Allocator::default();
    if parse_expression(&allocator, main_code).is_err() {
        return;
    }
    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed_end = raw.trim_end().len();
    if leading_ws >= trimmed_end {
        return;
    }
    out.push(Finding {
        rule: RULE_NO_DEPRECATED_FILTER,
        message: "Filters are deprecated.".to_string(),
        start: span.start + u32::try_from(leading_ws).unwrap_or(0),
        end: span.start + u32::try_from(trimmed_end).unwrap_or(0),
        edits: Vec::new(),
    });
}

fn split_vue_filters(exp: &str) -> Vec<&str> {
    let bytes = exp.as_bytes();
    let len = bytes.len();
    let mut result = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut in_template = false;
    let mut in_regex = false;
    let mut curly = 0i32;
    let mut square = 0i32;
    let mut paren = 0i32;
    let mut last_filter_index = 0usize;
    let mut prev = 0u8;

    let mut i = 0;
    while i < len {
        let c = bytes[i];
        if in_single {
            if c == b'\'' && prev != b'\\' {
                in_single = false;
            }
        } else if in_double {
            if c == b'"' && prev != b'\\' {
                in_double = false;
            }
        } else if in_template {
            if c == b'`' && prev != b'\\' {
                in_template = false;
            }
        } else if in_regex {
            if c == b'/' && prev != b'\\' {
                in_regex = false;
            }
        } else if c == b'|'
            && bytes.get(i + 1) != Some(&b'|')
            && (i == 0 || bytes[i - 1] != b'|')
            && curly == 0
            && square == 0
            && paren == 0
        {
            result.push(&exp[last_filter_index..i]);
            last_filter_index = i + 1;
        } else {
            match c {
                b'"' => in_double = true,
                b'\'' => in_single = true,
                b'`' => in_template = true,
                b'(' => paren += 1,
                b')' => paren -= 1,
                b'[' => square += 1,
                b']' => square -= 1,
                b'{' => curly += 1,
                b'}' => curly -= 1,
                b'/' => {
                    // Distinguish regex literal from division using previous non-whitespace char.
                    let mut j = i;
                    let mut p = 0u8;
                    while j > 0 {
                        j -= 1;
                        if !bytes[j].is_ascii_whitespace() {
                            p = bytes[j];
                            break;
                        }
                    }
                    if p == 0
                        || matches!(
                            p,
                            b'(' | b',' | b'=' | b':' | b'[' | b'!' | b'&' | b'|' | b'?' | b'{'
                                | b'}' | b';' | b'+' | b'-' | b'*' | b'%' | b'^' | b'~' | b'<'
                                | b'>'
                        )
                    {
                        in_regex = true;
                    }
                }
                _ => {}
            }
        }
        prev = if c == b'\\' && prev == b'\\' { 0 } else { c };
        i += 1;
    }

    result.push(&exp[last_filter_index..]);
    result
}

fn is_slot_ignored(
    root: &Root<'_>,
    parent: NodeId,
    template_id: NodeId,
    raw_name: &str,
    source: &str,
    options: &NoDeprecatedSlotAttributeOptions,
) -> bool {
    let pascal = pascal_case(raw_name);
    let kebab = kebab_case(raw_name);
    if options.ignore.is_match(raw_name)
        || options.ignore.is_match(&pascal)
        || options.ignore.is_match(&kebab)
    {
        return true;
    }
    if parent != template_id
        && let NodeKind::Element(parent_el) = &root[parent].kind
    {
        let parent_name = parent_el.name.slice(source);
        if options.ignore_parents.is_match(parent_name) {
            return true;
        }
    }
    false
}

fn can_convert_from_plain_slot(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    template_id: NodeId,
    element: &Element<'_>,
    slot_attr: &Attribute<'_>,
    source: &str,
) -> bool {
    if !can_convert_to_v_slot(root, id, parent, template_id, element, source) {
        return false;
    }
    let Some(val) = slot_attr.value else {
        return true;
    };
    val.span
        .slice(source)
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn can_convert_from_bind_slot(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    template_id: NodeId,
    element: &Element<'_>,
    slot_attr: &Attribute<'_>,
    source: &str,
) -> bool {
    if !can_convert_to_v_slot(root, id, parent, template_id, element, source) {
        return false;
    }
    let Some(val) = slot_attr.value else {
        return true;
    };
    let allocator = Allocator::default();
    parse_expression(&allocator, val.span.slice(source))
        .is_ok_and(|expr| matches!(unwrap_parens(&expr), Expression::Identifier(_)))
}

fn can_convert_slot_scope(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    template_id: NodeId,
    element: &Element<'_>,
    source: &str,
) -> bool {
    if !can_convert_to_v_slot(root, id, parent, template_id, element, source) {
        return false;
    }
    get_plain_attr(element, source, "slot").is_none()
        && get_bind_directive(element, source, "slot").is_none()
}

fn can_convert_to_v_slot(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    template_id: NodeId,
    element: &Element<'_>,
    source: &str,
) -> bool {
    if parent == template_id {
        return false;
    }
    let NodeKind::Element(owner) = &root[parent].kind else {
        return false;
    };
    if !is_custom_component(owner, source) || owner.key == "component" {
        return false;
    }

    let target = extract_slot_context(element, source);
    if target.has_v_for && target.v_for_rhs.is_none() {
        return false;
    }

    // Group sibling elements into `v-if` / `v-else-if` / `v-else` chains.
    let mut chains: Vec<Vec<(NodeId, &Element<'_>)>> = Vec::new();
    for (child_id, child_node) in root.children(parent) {
        let NodeKind::Element(child_el) = &child_node.kind else {
            continue;
        };
        let is_cont = !has_v_pre(child_el, source)
            && (get_directive(child_el, source, "else-if").is_some()
                || get_directive(child_el, source, "else").is_some());
        if is_cont && let Some(last) = chains.last_mut() {
            last.push((child_id, child_el));
        } else {
            chains.push(vec![(child_id, child_el)]);
        }
    }

    for chain in chains {
        if chain.iter().any(|(cid, _)| *cid == id) {
            continue;
        }
        for (_, sib_el) in chain {
            let sib = extract_slot_context(sib_el, source);
            match (&target.v_for_rhs, &sib.v_for_rhs) {
                (None, None) => {
                    if target.normalized_name == sib.normalized_name {
                        return false;
                    }
                }
                (Some(a_rhs), Some(b_rhs))
                    if js_tokens_equal(a_rhs, b_rhs)
                        && target.used_v_for_vars == sib.used_v_for_vars =>
                {
                    return false;
                }
                _ => {}
            }
        }
    }
    true
}

struct SlotContext {
    has_v_for: bool,
    v_for_rhs: Option<String>,
    used_v_for_vars: Vec<String>,
    normalized_name: String,
}

fn extract_slot_context(element: &Element<'_>, source: &str) -> SlotContext {
    let plain_slot = get_plain_attr(element, source, "slot");
    let bind_slot = get_bind_directive(element, source, "slot");
    let v_for = get_directive(element, source, "for");

    let normalized_name = if let Some(attr) = plain_slot {
        attr.value.map_or_else(|| "default".to_string(), |v| v.span.slice(source).to_string())
    } else if let Some(attr) = bind_slot {
        match attr.value {
            Some(v) => format!("[{}]", quoted_attr_value_text(v, source)),
            None => "[null]".to_string(),
        }
    } else {
        "default".to_string()
    };

    let mut v_for_rhs = None;
    let mut used_v_for_vars = Vec::new();
    if let (Some(bind_attr), Some(v_for_attr)) = (bind_slot, v_for)
        && let (Some(bind_val), Some(v_for_val)) = (bind_attr.value, v_for_attr.value)
        && let Some((lhs, rhs)) = split_v_for_raw(v_for_val.span.slice(source))
    {
        let mut vars = Vec::new();
        extract_v_for_binding_names(lhs, &mut vars);
        let refs = collect_expression_references(bind_val.span.slice(source));
        let used: Vec<String> = vars.into_iter().filter(|v| refs.contains(v)).collect();
        if !used.is_empty() {
            v_for_rhs = Some(rhs.trim().to_string());
            used_v_for_vars = used;
        }
    }

    SlotContext { has_v_for: v_for.is_some(), v_for_rhs, used_v_for_vars, normalized_name }
}

fn quoted_attr_value_text(
    val: oxc_htmlish_parser::ast::AttributeValue,
    source: &str,
) -> &str {
    let q = u32::from(val.quote != Quote::None);
    let start = val.span.start.saturating_sub(q) as usize;
    let end = ((val.span.end + q) as usize).min(source.len());
    &source[start..end]
}

fn build_slot_to_v_slot_edits(
    element: &Element<'_>,
    element_span: Span,
    slot_attr: &Attribute<'_>,
    slot_name: Option<&str>,
    is_v_bind: bool,
    source: &str,
) -> Vec<Edit> {
    let scope_attr = get_plain_attr(element, source, "slot-scope")
        .or_else(|| (element.key == "template").then(|| get_plain_attr(element, source, "scope")).flatten());

    let name_arg = match slot_name {
        Some(name) if !name.is_empty() => {
            if is_v_bind { format!(":[{name}]") } else { format!(":{name}") }
        }
        _ => String::new(),
    };
    let scope_val = scope_attr
        .and_then(|s| s.value)
        .map_or_else(String::new, |v| format!("={}", quoted_attr_value_text(v, source)));
    let replace_text = format!("v-slot{name_arg}{scope_val}");

    let mut edits = Vec::new();
    let slot_span = slot_attr.span();

    if element.key == "template" {
        edits.push(Edit { start: slot_span.start, end: slot_span.end, text: replace_text });
        if let Some(scope) = scope_attr {
            let s = scope.span();
            edits.push(Edit { start: s.start, end: s.end, text: String::new() });
        }
    } else {
        edits.push(Edit { start: slot_span.start, end: slot_span.end, text: String::new() });
        if let Some(scope) = scope_attr {
            let s = scope.span();
            edits.push(Edit { start: s.start, end: s.end, text: String::new() });
        }
        let v_for = get_directive(element, source, "for");
        let v_for_text = if let Some(vf) = v_for {
            let s = vf.span();
            edits.push(Edit { start: s.start, end: s.end, text: String::new() });
            format!("{} ", s.slice(source))
        } else {
            String::new()
        };
        edits.push(Edit {
            start: element_span.start,
            end: element_span.start,
            text: format!("<template {v_for_text}{replace_text}>\n"),
        });
        edits.push(Edit {
            start: element_span.end,
            end: element_span.end,
            text: "\n</template>".to_string(),
        });
    }
    edits
}

fn build_slot_scope_to_v_slot_edits(
    element: &Element<'_>,
    element_span: Span,
    scope_attr: &Attribute<'_>,
    source: &str,
) -> Vec<Edit> {
    let replace_text = match scope_attr.value {
        Some(v) => format!("v-slot={}", quoted_attr_value_text(v, source)),
        None => "v-slot".to_string(),
    };
    let attr_span = scope_attr.span();
    if element.key == "template" {
        return vec![Edit { start: attr_span.start, end: attr_span.end, text: replace_text }];
    }

    // Remove the whitespace preceding `slot-scope` along with the attribute itself
    // (mirrors ESLint's `fixer.removeRange([tokenBefore.range[1], scopeAttr.range[1]])`).
    let mut remove_start = attr_span.start as usize;
    let bytes = source.as_bytes();
    while remove_start > element.start_tag.start as usize
        && bytes[remove_start - 1].is_ascii_whitespace()
    {
        remove_start -= 1;
    }

    vec![
        Edit {
            start: element_span.start,
            end: element_span.start,
            text: format!("<template {replace_text}>\n"),
        },
        Edit {
            start: u32::try_from(remove_start).unwrap_or(attr_span.start),
            end: attr_span.end,
            text: String::new(),
        },
        Edit {
            start: element_span.end,
            end: element_span.end,
            text: "\n</template>".to_string(),
        },
    ]
}

fn keycode_to_key(code: i64) -> Option<&'static str> {
    match code {
        8 => Some("backspace"),
        9 => Some("tab"),
        13 => Some("enter"),
        16 => Some("shift"),
        17 => Some("ctrl"),
        18 => Some("alt"),
        19 => Some("pause"),
        20 => Some("caps-lock"),
        27 => Some("escape"),
        32 => Some("space"),
        33 => Some("page-up"),
        34 => Some("page-down"),
        35 => Some("end"),
        36 => Some("home"),
        37 => Some("arrow-left"),
        38 => Some("arrow-up"),
        39 => Some("arrow-right"),
        40 => Some("arrow-down"),
        45 => Some("insert"),
        46 => Some("delete"),
        65 => Some("a"),
        66 => Some("b"),
        67 => Some("c"),
        68 => Some("d"),
        69 => Some("e"),
        70 => Some("f"),
        71 => Some("g"),
        72 => Some("h"),
        73 => Some("i"),
        74 => Some("j"),
        75 => Some("k"),
        76 => Some("l"),
        77 => Some("m"),
        78 => Some("n"),
        79 => Some("o"),
        80 => Some("p"),
        81 => Some("q"),
        82 => Some("r"),
        83 => Some("s"),
        84 => Some("t"),
        85 => Some("u"),
        86 => Some("v"),
        87 => Some("w"),
        88 => Some("x"),
        89 => Some("y"),
        90 => Some("z"),
        112 => Some("f1"),
        113 => Some("f2"),
        114 => Some("f3"),
        115 => Some("f4"),
        116 => Some("f5"),
        117 => Some("f6"),
        118 => Some("f7"),
        119 => Some("f8"),
        120 => Some("f9"),
        121 => Some("f10"),
        122 => Some("f11"),
        123 => Some("f12"),
        144 => Some("num-lock"),
        145 => Some("scroll-lock"),
        _ => None,
    }
}
