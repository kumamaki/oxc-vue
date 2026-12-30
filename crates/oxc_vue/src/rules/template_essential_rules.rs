//! Essential template structure & attribute rules:
//! - `vue/no-duplicate-attributes`
//! - `vue/no-lone-template`
//! - `vue/no-multiple-template-root`
//! - `vue/no-template-key`
//! - `vue/no-textarea-mustache`
//! - `vue/no-v-text-v-html-on-component`
//! - `vue/no-child-content`
//! - `vue/require-component-is`
//! - `vue/require-toggle-inside-transition`

use oxc_allocator::Allocator;
use oxc_ast::ast::Expression;
use oxc_htmlish_parser::ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Root};
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Finding,
    casing::{kebab_case, pascal_case},
    expr::{parse_expression, unwrap_parens},
    sfc::{
        SfcDocument, canonical_directive_name, get_bind_directive, get_directive, get_plain_attr,
        has_bind_directive, has_plain_attr, has_v_pre, is_custom_component,
        is_custom_component_with_ns,
    },
};

pub const RULE_NO_DUPLICATE_ATTRIBUTES: &str = "vue/no-duplicate-attributes";
pub const RULE_NO_LONE_TEMPLATE: &str = "vue/no-lone-template";
pub const RULE_NO_MULTIPLE_TEMPLATE_ROOT: &str = "vue/no-multiple-template-root";
pub const RULE_NO_TEMPLATE_KEY: &str = "vue/no-template-key";
pub const RULE_NO_TEXTAREA_MUSTACHE: &str = "vue/no-textarea-mustache";
pub const RULE_NO_V_TEXT_V_HTML_ON_COMPONENT: &str = "vue/no-v-text-v-html-on-component";
pub const RULE_NO_CHILD_CONTENT: &str = "vue/no-child-content";
pub const RULE_REQUIRE_COMPONENT_IS: &str = "vue/require-component-is";
pub const RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION: &str = "vue/require-toggle-inside-transition";

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoDuplicateAttributesOptions {
    pub allow_coexist_class: bool,
    pub allow_coexist_style: bool,
}

impl Default for NoDuplicateAttributesOptions {
    fn default() -> Self {
        Self { allow_coexist_class: true, allow_coexist_style: true }
    }
}

impl NoDuplicateAttributesOptions {
    /// Parse ESLint options `[{ allowCoexistClass?: boolean, allowCoexistStyle?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoLoneTemplateOptions {
    pub ignore_accessible: bool,
}

impl NoLoneTemplateOptions {
    /// Parse ESLint options `[{ ignoreAccessible?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoMultipleTemplateRootOptions {
    pub disallow_comments: bool,
}

impl NoMultipleTemplateRootOptions {
    /// Parse ESLint options `[{ disallowComments?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawNoVTextVHtmlOptions {
    allow: Vec<String>,
    ignore_element_namespaces: bool,
}

#[derive(Debug, Default, Clone)]
pub struct NoVTextVHtmlOnComponentOptions {
    pub allow: FxHashSet<String>,
    pub ignore_element_namespaces: bool,
}

impl NoVTextVHtmlOnComponentOptions {
    /// Parse ESLint options `[{ allow?: string[], ignoreElementNamespaces?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        let parsed: RawNoVTextVHtmlOptions = parse_single_object(raw)?;
        Ok(Self {
            allow: parsed.allow.into_iter().collect(),
            ignore_element_namespaces: parsed.ignore_element_namespaces,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawNoChildContentOptions {
    additional_directives: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NoChildContentOptions {
    pub directives: FxHashSet<String>,
}

impl Default for NoChildContentOptions {
    fn default() -> Self {
        let mut directives = FxHashSet::default();
        directives.insert("html".to_string());
        directives.insert("text".to_string());
        Self { directives }
    }
}

impl NoChildContentOptions {
    /// Parse ESLint options `[{ additionalDirectives: string[] }]`.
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
        let parsed: RawNoChildContentOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        if parsed.additional_directives.is_empty() {
            return Err("`additionalDirectives` must contain at least one item.".to_string());
        }
        let mut out = Self::default();
        out.directives.extend(parsed.additional_directives);
        Ok(out)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawRequireToggleOptions {
    additional_directives: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RequireToggleInsideTransitionOptions {
    pub allowed_directives: Vec<String>,
    pub display_list: String,
}

impl Default for RequireToggleInsideTransitionOptions {
    fn default() -> Self {
        let allowed_directives = vec!["if".to_string(), "show".to_string()];
        let display_list = format_directive_list(&allowed_directives);
        Self { allowed_directives, display_list }
    }
}

impl RequireToggleInsideTransitionOptions {
    /// Parse ESLint options `[{ additionalDirectives?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        let parsed: RawRequireToggleOptions = parse_single_object(raw)?;
        let mut allowed_directives = vec!["if".to_string(), "show".to_string()];
        allowed_directives.extend(parsed.additional_directives);
        let display_list = format_directive_list(&allowed_directives);
        Ok(Self { allowed_directives, display_list })
    }
}

fn format_directive_list(directives: &[String]) -> String {
    let mut out = String::new();
    for (idx, directive) in directives.iter().enumerate() {
        if idx == 0 {
            out.push_str("`v-");
            out.push_str(directive);
            out.push('`');
        } else if idx + 1 < directives.len() {
            out.push_str(", `v-");
            out.push_str(directive);
            out.push('`');
        } else {
            out.push_str(" or `v-");
            out.push_str(directive);
            out.push('`');
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct TemplateEssentialConfig {
    pub no_duplicate_attributes: Option<NoDuplicateAttributesOptions>,
    pub no_lone_template: Option<NoLoneTemplateOptions>,
    pub no_multiple_template_root: Option<NoMultipleTemplateRootOptions>,
    pub no_template_key: bool,
    pub no_textarea_mustache: bool,
    pub no_v_text_v_html_on_component: Option<NoVTextVHtmlOnComponentOptions>,
    pub no_child_content: Option<NoChildContentOptions>,
    pub require_component_is: bool,
    pub require_toggle_inside_transition: Option<RequireToggleInsideTransitionOptions>,
}

impl TemplateEssentialConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_duplicate_attributes.is_some()
            || self.no_lone_template.is_some()
            || self.no_multiple_template_root.is_some()
            || self.no_template_key
            || self.no_textarea_mustache
            || self.no_v_text_v_html_on_component.is_some()
            || self.no_child_content.is_some()
            || self.require_component_is
            || self.require_toggle_inside_transition.is_some()
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &TemplateEssentialConfig, out: &mut Vec<Finding>) {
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

    if let Some(opts) = config.no_multiple_template_root {
        check_no_multiple_template_root(root, template_id, doc.source, opts, out);
    }

    walk_children(root, template_id, template_id, doc.source, config, out);
}

fn check_no_multiple_template_root(
    root: &Root<'_>,
    template_id: NodeId,
    source: &str,
    options: NoMultipleTemplateRootOptions,
    out: &mut Vec<Finding>,
) {
    let mut root_elements: Vec<&Element<'_>> = Vec::new();
    let mut extra_text = None;
    let mut extra_element = None;
    let mut is_v_if = false;

    for (_, node) in root.children(template_id) {
        match &node.kind {
            NodeKind::Comment(_) => {
                if options.disallow_comments {
                    out.push(Finding {
                        rule: RULE_NO_MULTIPLE_TEMPLATE_ROOT,
                        message: "The template root disallows comments.".to_string(),
                        start: node.span.start,
                        end: node.span.end,
                        edits: Vec::new(),
                    });
                }
            }
            NodeKind::Element(element) => {
                if root_elements.is_empty() {
                    root_elements.push(element);
                    is_v_if =
                        !has_v_pre(element, source) && get_directive(element, source, "if").is_some();
                } else if is_v_if
                    && !has_v_pre(element, source)
                    && get_directive(element, source, "else-if").is_some()
                {
                    root_elements.push(element);
                } else if is_v_if
                    && !has_v_pre(element, source)
                    && get_directive(element, source, "else").is_some()
                {
                    root_elements.push(element);
                    is_v_if = false;
                } else {
                    extra_element = Some(node.span);
                }
            }
            NodeKind::Text(_) | NodeKind::Interpolation(_) | NodeKind::Cdata
                if !node.span.slice(source).trim().is_empty() =>
            {
                extra_text = Some(node.span);
            }
            _ => {}
        }
    }

    if let Some(span) = extra_text {
        out.push(Finding {
            rule: RULE_NO_MULTIPLE_TEMPLATE_ROOT,
            message: "The template root requires an element rather than texts.".to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    } else if let Some(span) = extra_element {
        out.push(Finding {
            rule: RULE_NO_MULTIPLE_TEMPLATE_ROOT,
            message: "The template root requires exactly one element.".to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    } else {
        for element in root_elements {
            let name = element.key;
            if matches!(name, "template" | "slot") {
                out.push(Finding {
                    rule: RULE_NO_MULTIPLE_TEMPLATE_ROOT,
                    message: format!("The template root disallows '<{name}>' elements."),
                    start: element.start_tag.start,
                    end: element.start_tag.end,
                    edits: Vec::new(),
                });
            }
            if !has_v_pre(element, source) && get_directive(element, source, "for").is_some() {
                out.push(Finding {
                    rule: RULE_NO_MULTIPLE_TEMPLATE_ROOT,
                    message: "The template root disallows 'v-for' directives.".to_string(),
                    start: element.start_tag.start,
                    end: element.start_tag.end,
                    edits: Vec::new(),
                });
            }
        }
    }
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    template_id: NodeId,
    source: &str,
    config: &TemplateEssentialConfig,
    out: &mut Vec<Finding>,
) {
    let mut first_child_element_seen = false;
    let parent_is_transition = parent != template_id
        && matches!(
            &root[parent].kind,
            NodeKind::Element(el) if el.key.eq_ignore_ascii_case("transition")
        );

    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };

        if let Some(opts) = config.no_duplicate_attributes {
            check_no_duplicate_attributes(element, source, opts, out);
        }

        if has_v_pre(element, source) {
            first_child_element_seen = true;
            continue;
        }

        if let Some(opts) = config.no_lone_template
            && element.key == "template"
        {
            check_no_lone_template(element, source, opts, out);
        }

        if config.no_template_key
            && element.key == "template"
            && get_directive(element, source, "for").is_none()
            && let Some(key_attr) = get_plain_attr(element, source, "key")
                .or_else(|| get_bind_directive(element, source, "key"))
        {
            let span = key_attr.span();
            out.push(Finding {
                rule: RULE_NO_TEMPLATE_KEY,
                message: "'<template>' cannot be keyed. Place the key on real elements instead."
                    .to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }

        if config.no_textarea_mustache && element.name.slice(source) == "textarea" {
            for (_, child) in root.children(id) {
                if matches!(child.kind, NodeKind::Interpolation(_)) {
                    out.push(Finding {
                        rule: RULE_NO_TEXTAREA_MUSTACHE,
                        message: "Unexpected mustache. Use 'v-model' instead.".to_string(),
                        start: child.span.start,
                        end: child.span.end,
                        edits: Vec::new(),
                    });
                }
            }
        }

        if let Some(opts) = &config.no_v_text_v_html_on_component {
            check_no_v_text_v_html_on_component(element, source, opts, out);
        }

        if let Some(opts) = &config.no_child_content {
            check_no_child_content(root, id, element, source, opts, out);
        }

        if config.require_component_is
            && element.key == "component"
            && !has_bind_directive(element, source, "is")
        {
            out.push(Finding {
                rule: RULE_REQUIRE_COMPONENT_IS,
                message: "Expected '<component>' elements to have 'v-bind:is' attribute."
                    .to_string(),
                start: node.span.start,
                end: node.span.end,
                edits: Vec::new(),
            });
        }

        if !first_child_element_seen
            && parent_is_transition
            && let Some(opts) = &config.require_toggle_inside_transition
            && let NodeKind::Element(parent_el) = &root[parent].kind
        {
            check_require_toggle_inside_transition(parent_el, element, source, opts, out);
        }

        first_child_element_seen = true;
        walk_children(root, id, template_id, source, config, out);
    }
}

fn check_no_duplicate_attributes(
    element: &Element<'_>,
    source: &str,
    options: NoDuplicateAttributesOptions,
    out: &mut Vec<Finding>,
) {
    let mut directive_names: FxHashSet<&str> = FxHashSet::default();
    let mut attribute_names: FxHashSet<&str> = FxHashSet::default();

    for attr in &element.attributes {
        let (is_dir, name) = match &attr.kind {
            AttributeKind::Plain => (false, attr.name.slice(source)),
            AttributeKind::Vue(dir) => {
                if !matches!(dir.name.slice(source), "bind" | ":" | ".") {
                    continue;
                }
                let Some(arg) = dir.argument else {
                    continue;
                };
                if arg.dynamic {
                    continue;
                }
                (true, arg.span.slice(source))
            }
            _ => continue,
        };

        let is_dup = if (options.allow_coexist_style && name == "style")
            || (options.allow_coexist_class && name == "class")
        {
            if is_dir { directive_names.contains(name) } else { attribute_names.contains(name) }
        } else {
            directive_names.contains(name) || attribute_names.contains(name)
        };

        if is_dup {
            let span = attr.span();
            out.push(Finding {
                rule: RULE_NO_DUPLICATE_ATTRIBUTES,
                message: format!("Duplicate attribute '{name}'."),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }

        if is_dir {
            directive_names.insert(name);
        } else {
            attribute_names.insert(name);
        }
    }
}

fn check_no_lone_template(
    element: &Element<'_>,
    source: &str,
    options: NoLoneTemplateOptions,
    out: &mut Vec<Finding>,
) {
    let has_purpose = element.attributes.iter().any(|attr| {
        if let AttributeKind::Vue(dir) = &attr.kind {
            let canon = canonical_directive_name(dir.name.slice(source));
            if matches!(canon, "if" | "else" | "else-if" | "for" | "slot" | "slot-scope" | "scope")
            {
                return true;
            }
        }
        let key_name = attr_key_name(attr, source);
        if matches!(key_name, Some("slot" | "slot-scope" | "scope")) {
            return true;
        }
        options.ignore_accessible && matches!(key_name, Some("id" | "ref"))
    });

    if !has_purpose {
        out.push(Finding {
            rule: RULE_NO_LONE_TEMPLATE,
            message: "`<template>` requires a directive.".to_string(),
            start: element.start_tag.start,
            end: element.start_tag.end,
            edits: Vec::new(),
        });
    }
}

fn attr_key_name<'a>(attr: &Attribute<'a>, source: &'a str) -> Option<&'a str> {
    match &attr.kind {
        AttributeKind::Plain => Some(attr.name.slice(source)),
        AttributeKind::Vue(dir) => {
            if !matches!(dir.name.slice(source), "bind" | ":" | ".") {
                return None;
            }
            let arg = dir.argument?;
            (!arg.dynamic).then(|| arg.span.slice(source))
        }
        _ => None,
    }
}

fn check_no_v_text_v_html_on_component(
    element: &Element<'_>,
    source: &str,
    options: &NoVTextVHtmlOnComponentOptions,
    out: &mut Vec<Finding>,
) {
    if !is_custom_component_with_ns(element, source, options.ignore_element_namespaces) {
        return;
    }
    let raw_name = element.name.slice(source);
    if options.allow.contains(raw_name)
        || options.allow.contains(&pascal_case(raw_name))
        || options.allow.contains(&kebab_case(raw_name))
    {
        return;
    }

    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let name = dir.name.slice(source);
        if matches!(name, "text" | "html") {
            let span = attr.span();
            out.push(Finding {
                rule: RULE_NO_V_TEXT_V_HTML_ON_COMPONENT,
                message: format!(
                    "Using v-{name} on a component may break the component's content."
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn check_no_child_content(
    root: &Root<'_>,
    id: NodeId,
    element: &Element<'_>,
    source: &str,
    options: &NoChildContentOptions,
    out: &mut Vec<Finding>,
) {
    if element.end_tag.is_none() {
        return;
    }

    let mut min_start = u32::MAX;
    let mut max_end = 0u32;
    let mut has_non_empty_child = false;

    for (_, child) in root.children(id) {
        min_start = min_start.min(child.span.start);
        max_end = max_end.max(child.span.end);
        let is_empty_text = matches!(child.kind, NodeKind::Text(_))
            && child.span.slice(source).trim().is_empty();
        if !is_empty_text {
            has_non_empty_child = true;
        }
    }

    if !has_non_empty_child || min_start > max_end {
        return;
    }

    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let name = canonical_directive_name(dir.name.slice(source));
        if options.directives.contains(name) {
            out.push(Finding {
                rule: RULE_NO_CHILD_CONTENT,
                message: format!(
                    "Child content is disallowed because it will be overwritten by the v-{name} directive."
                ),
                start: min_start,
                end: max_end,
                edits: Vec::new(),
            });
        }
    }
}

fn check_require_toggle_inside_transition(
    parent: &Element<'_>,
    child: &Element<'_>,
    source: &str,
    options: &RequireToggleInsideTransitionOptions,
    out: &mut Vec<Finding>,
) {
    if is_custom_component(child, source) || child.key == "slot" {
        return;
    }
    if has_plain_attr(parent, source, "appear") {
        return;
    }
    if let Some(bind_appear) = get_bind_directive(parent, source, "appear")
        && is_valid_bind_appear(bind_appear, source)
    {
        return;
    }
    if has_bind_directive(child, source, "key") {
        return;
    }
    if options
        .allowed_directives
        .iter()
        .any(|dir_name| get_directive(child, source, dir_name).is_some())
    {
        return;
    }

    out.push(Finding {
        rule: RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION,
        message: format!(
            "The element inside `<transition>` is expected to have a {} directive.",
            options.display_list
        ),
        start: child.start_tag.start,
        end: child.start_tag.end,
        edits: Vec::new(),
    });
}

fn is_valid_bind_appear(attr: &Attribute<'_>, source: &str) -> bool {
    let Some(val) = attr.value else {
        return true;
    };
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, val.span.slice(source)) else {
        return true;
    };
    !matches!(unwrap_parens(&expr), Expression::BooleanLiteral(lit) if !lit.value)
}

fn parse_single_object<T: Default + for<'de> Deserialize<'de>>(
    raw: &[serde_json::Value],
) -> Result<T, String> {
    if raw.is_empty() {
        return Ok(T::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
}
