//! `v-for` template rules:
//! - `vue/require-v-for-key`
//! - `vue/no-use-v-if-with-v-for`
//! - `vue/no-use-v-else-with-v-for`
//! - `vue/no-v-for-template-key`
//! - `vue/no-v-for-template-key-on-child`

use oxc_allocator::Allocator;
use oxc_ast::ast::Expression;
use oxc_htmlish_parser::ast::{Attribute, Element, NodeId, NodeKind, Root};
use serde::Deserialize;

use crate::{
    Finding,
    expr::{
        collect_expression_references, extract_v_for_binding_names, parse_expression,
        split_v_for_raw, unwrap_parens,
    },
    sfc::{
        SfcDocument, get_bind_directive, get_directive, get_plain_attr, has_bind_directive,
        has_v_pre, is_custom_component,
    },
};

pub const RULE_REQUIRE_V_FOR_KEY: &str = "vue/require-v-for-key";
pub const RULE_NO_USE_V_IF_WITH_V_FOR: &str = "vue/no-use-v-if-with-v-for";
pub const RULE_NO_USE_V_ELSE_WITH_V_FOR: &str = "vue/no-use-v-else-with-v-for";
pub const RULE_NO_V_FOR_TEMPLATE_KEY: &str = "vue/no-v-for-template-key";
pub const RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD: &str = "vue/no-v-for-template-key-on-child";

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoUseVIfWithVForOptions {
    pub allow_using_iteration_var: bool,
}

impl NoUseVIfWithVForOptions {
    /// Parse ESLint options `[{ allowUsingIterationVar?: boolean }]`.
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
        serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
    }
}

#[derive(Debug, Default, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "one enable bit per v-for rule")]
pub struct VForRuleConfig {
    pub require_v_for_key: bool,
    pub no_use_v_if_with_v_for: Option<NoUseVIfWithVForOptions>,
    pub no_use_v_else_with_v_for: bool,
    pub no_v_for_template_key: bool,
    pub no_v_for_template_key_on_child: bool,
}

impl VForRuleConfig {
    pub const fn any_enabled(self) -> bool {
        self.require_v_for_key
            || self.no_use_v_if_with_v_for.is_some()
            || self.no_use_v_else_with_v_for
            || self.no_v_for_template_key
            || self.no_v_for_template_key_on_child
    }
}

pub fn check(doc: &SfcDocument<'_>, config: VForRuleConfig, out: &mut Vec<Finding>) {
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
    walk_children(root, template_id, doc.source, config, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    config: VForRuleConfig,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        if let Some(v_for_attr) = get_directive(element, source, "for") {
            if config.require_v_for_key {
                check_require_v_for_key(root, id, element, source, out);
            }

            if let Some(opts) = config.no_use_v_if_with_v_for
                && let Some(v_if_attr) = get_directive(element, source, "if")
            {
                check_no_use_v_if_with_v_for(v_for_attr, v_if_attr, source, opts, out);
            }

            if config.no_use_v_else_with_v_for {
                if get_directive(element, source, "else-if").is_some() {
                    out.push(Finding {
                        rule: RULE_NO_USE_V_ELSE_WITH_V_FOR,
                        message: "Unexpected `v-else-if` and `v-for` on the same element. Move `v-else-if` to a wrapper element instead.".to_string(),
                        start: node.span.start,
                        end: node.span.end,
                        edits: Vec::new(),
                    });
                } else if get_directive(element, source, "else").is_some() {
                    out.push(Finding {
                        rule: RULE_NO_USE_V_ELSE_WITH_V_FOR,
                        message: "Unexpected `v-else` and `v-for` on the same element. Move `v-else` to a wrapper element instead.".to_string(),
                        start: node.span.start,
                        end: node.span.end,
                        edits: Vec::new(),
                    });
                }
            }

            if element.key == "template" {
                if config.no_v_for_template_key
                    && let Some(key_attr) = get_plain_attr(element, source, "key")
                        .or_else(|| get_bind_directive(element, source, "key"))
                {
                    let span = key_attr.span();
                    out.push(Finding {
                        rule: RULE_NO_V_FOR_TEMPLATE_KEY,
                        message: "'<template v-for>' cannot be keyed. Place the key on real elements instead.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }

                if config.no_v_for_template_key_on_child {
                    check_no_v_for_template_key_on_child(root, id, element, v_for_attr, source, out);
                }
            }
        }

        walk_children(root, id, source, config, out);
    }
}

fn check_require_v_for_key(
    root: &Root<'_>,
    id: NodeId,
    element: &Element<'_>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    if has_bind_directive(element, source, "key") {
        return;
    }
    if matches!(element.key, "template" | "slot") {
        for (child_id, child_node) in root.children(id) {
            if let NodeKind::Element(child_el) = &child_node.kind {
                check_require_v_for_key(root, child_id, child_el, source, out);
            }
        }
    } else if !is_custom_component(element, source) {
        out.push(Finding {
            rule: RULE_REQUIRE_V_FOR_KEY,
            message: "Elements in iteration expect to have 'v-bind:key' directives.".to_string(),
            start: element.start_tag.start,
            end: element.start_tag.end,
            edits: Vec::new(),
        });
    }
}

fn check_no_use_v_if_with_v_for(
    v_for_attr: &Attribute<'_>,
    v_if_attr: &Attribute<'_>,
    source: &str,
    options: NoUseVIfWithVForOptions,
    out: &mut Vec<Finding>,
) {
    let v_if_span = v_if_attr.span();
    let v_for_parts = v_for_attr.value.and_then(|v| split_v_for_raw(v.span.slice(source)));
    let mut v_for_vars = Vec::new();
    if let Some((lhs, _)) = v_for_parts {
        extract_v_for_binding_names(lhs, &mut v_for_vars);
    }

    let uses_iter_var = if let Some(v_if_val) = v_if_attr.value
        && !v_for_vars.is_empty()
    {
        let refs = collect_expression_references(v_if_val.span.slice(source));
        v_for_vars.iter().any(|var| refs.contains(var))
    } else {
        false
    };

    if uses_iter_var {
        if options.allow_using_iteration_var {
            return;
        }
        let Some((_, rhs_raw)) = v_for_parts else {
            return;
        };
        let rhs_trimmed = rhs_raw.trim();
        let allocator = Allocator::default();
        let is_ident = parse_expression(&allocator, rhs_trimmed)
            .is_ok_and(|expr| matches!(unwrap_parens(&expr), Expression::Identifier(_)));
        let kind = if is_ident { "variable" } else { "expression" };
        out.push(Finding {
            rule: RULE_NO_USE_V_IF_WITH_V_FOR,
            message: format!(
                "The '{rhs_trimmed}' {kind} inside 'v-for' directive should be replaced with a computed property that returns a filtered array instead. You should not mix 'v-for' with 'v-if'."
            ),
            start: v_if_span.start,
            end: v_if_span.end,
            edits: Vec::new(),
        });
    } else {
        out.push(Finding {
            rule: RULE_NO_USE_V_IF_WITH_V_FOR,
            message: "This 'v-if' should be moved to the wrapper element.".to_string(),
            start: v_if_span.start,
            end: v_if_span.end,
            edits: Vec::new(),
        });
    }
}

fn check_no_v_for_template_key_on_child(
    root: &Root<'_>,
    id: NodeId,
    template_el: &Element<'_>,
    v_for_attr: &Attribute<'_>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let Some((lhs, _)) = v_for_attr.value.and_then(|v| split_v_for_raw(v.span.slice(source)))
    else {
        return;
    };
    let mut v_for_vars = Vec::new();
    extract_v_for_binding_names(lhs, &mut v_for_vars);
    if v_for_vars.is_empty() {
        return;
    }

    if let Some(template_key) = get_bind_directive(template_el, source, "key")
        && attr_uses_any_var(template_key, &v_for_vars, source)
    {
        return;
    }

    for (_, child_node) in root.children(id) {
        let NodeKind::Element(child_el) = &child_node.kind else {
            continue;
        };
        if has_v_pre(child_el, source)
            || get_directive(child_el, source, "if").is_some()
            || get_directive(child_el, source, "else-if").is_some()
            || get_directive(child_el, source, "else").is_some()
            || get_directive(child_el, source, "for").is_some()
        {
            continue;
        }
        if let Some(child_key) = get_bind_directive(child_el, source, "key")
            && attr_uses_any_var(child_key, &v_for_vars, source)
        {
            let span = child_key.span();
            out.push(Finding {
                rule: RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD,
                message: "`<template v-for>` key should be placed on the `<template>` tag."
                    .to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn attr_uses_any_var(attr: &Attribute<'_>, vars: &[String], source: &str) -> bool {
    let Some(val) = attr.value else {
        return false;
    };
    let refs = collect_expression_references(val.span.slice(source));
    vars.iter().any(|var| refs.contains(var))
}
