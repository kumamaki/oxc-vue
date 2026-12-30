//! `vue/valid-v-slot` — enforce valid `v-slot` directives.

use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Root, VueDirective},
};
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Finding,
    expr::{
        collect_expression_references, extract_slot_binding_names, extract_v_for_binding_names,
        is_empty_js, js_tokens_equal, split_v_for_raw,
    },
    sfc::{SfcDocument, get_directive, has_v_pre, is_custom_component, is_directive},
};

pub const RULE_NAME: &str = "vue/valid-v-slot";

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ValidVSlotOptions {
    pub allow_modifiers: bool,
}

impl ValidVSlotOptions {
    /// Parse ESLint options `[{ allowModifiers?: boolean }]`.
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

pub fn check(doc: &SfcDocument<'_>, options: ValidVSlotOptions, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, options, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    options: ValidVSlotOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let v_slots_on_element: Vec<(&Attribute<'_>, &VueDirective<'_>)> = element
            .attributes
            .iter()
            .filter_map(|attr| {
                let AttributeKind::Vue(dir) = &attr.kind else {
                    return None;
                };
                matches!(dir.name.slice(source), "slot" | "#").then_some((attr, dir.as_ref()))
            })
            .collect();

        if !v_slots_on_element.is_empty() {
            let is_template_el = element.key == "template";
            let owner_id = if is_template_el { parent } else { id };
            if let NodeKind::Element(owner_element) = &root[owner_id].kind {
                let owner_is_element = !is_template_el;
                let v_slot_groups_on_children =
                    collect_slot_directives_on_children(root, owner_id, source);

                for (slot_idx, &(attr, dir)) in v_slots_on_element.iter().enumerate() {
                    check_v_slot(
                        element,
                        owner_element,
                        owner_is_element,
                        attr,
                        dir,
                        slot_idx,
                        v_slots_on_element.len(),
                        &v_slot_groups_on_children,
                        source,
                        options,
                        out,
                    );
                }
            }
        }

        walk_children(root, id, source, options, out);
    }
}

#[expect(clippy::too_many_arguments, reason = "keeps per-directive check flat without wrapper struct")]
fn check_v_slot(
    element: &Element<'_>,
    owner_element: &Element<'_>,
    owner_is_element: bool,
    attr: &Attribute<'_>,
    dir: &VueDirective<'_>,
    slot_idx: usize,
    total_slots_on_element: usize,
    v_slot_groups_on_children: &[Vec<ChildSlotEntry<'_>>],
    source: &str,
    options: ValidVSlotOptions,
    out: &mut Vec<Finding>,
) {
    let attr_span = attr.span();
    let (slot_arg, slot_mods_span) = split_slot_arg_and_modifiers(attr, dir, source);
    let is_default_slot = match slot_arg {
        None => true,
        Some((arg_span, dynamic)) => !dynamic && arg_span.slice(source) == "default",
    };

    if !is_custom_component(owner_element, source) {
        out.push(Finding {
            rule: RULE_NAME,
            message: format!(
                "'v-slot' directive must be owned by a custom element, but '{}' is not.",
                owner_element.name.slice(source)
            ),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if !is_default_slot && element.key != "template" {
        out.push(Finding {
            rule: RULE_NAME,
            message: "Named slots must use '<template>' on a custom element.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if owner_is_element && !v_slot_groups_on_children.is_empty() {
        out.push(Finding {
            rule: RULE_NAME,
            message: "Default slot must use '<template>' on a custom element when there are other named slots.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if total_slots_on_element >= 2 && slot_idx > 0 {
        out.push(Finding {
            rule: RULE_NAME,
            message: "An element cannot have multiple 'v-slot' directives.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if !owner_is_element {
        let v_for = get_directive(element, source, "for");
        let current_v_for_info = v_for.and_then(|vf| extract_v_slot_v_for_info(dir, vf, source));
        let current_name = normalized_slot_name(attr, dir, source);

        let same_slot_groups: Vec<Vec<Span>> = v_slot_groups_on_children
            .iter()
            .filter_map(|group| {
                let matching: Vec<Span> = group
                    .iter()
                    .filter(|entry| {
                        if entry.normalized_name != current_name {
                            return false;
                        }
                        match (&current_v_for_info, &entry.v_for_info) {
                            (Some(a), Some(b)) => v_for_slot_infos_equal(a, b),
                            (None, None) => true,
                            _ => false,
                        }
                    })
                    .map(|entry| entry.attr_span)
                    .collect();
                (!matching.is_empty()).then_some(matching)
            })
            .collect();

        if same_slot_groups.len() >= 2 && !same_slot_groups[0].contains(&attr_span) {
            out.push(Finding {
                rule: RULE_NAME,
                message: "An element cannot have multiple '<template>' elements which are distributed to the same slot.".to_string(),
                start: attr_span.start,
                end: attr_span.end,
                edits: Vec::new(),
            });
        }

        if v_for.is_some() && current_v_for_info.is_none() {
            out.push(Finding {
                rule: RULE_NAME,
                message: "An element cannot have multiple '<template>' elements which are distributed to the same slot.".to_string(),
                start: attr_span.start,
                end: attr_span.end,
                edits: Vec::new(),
            });
        }
    }

    if is_using_scope_var(attr, dir, source) {
        out.push(Finding {
            rule: RULE_NAME,
            message: "Dynamic argument of 'v-slot' directive cannot use that slot parameter."
                .to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if let Some(mods_span) = slot_mods_span {
        let invalid_mods = if options.allow_modifiers { slot_arg.is_none() } else { true };
        if invalid_mods {
            out.push(Finding {
                rule: RULE_NAME,
                message: "'v-slot' directive doesn't support any modifier.".to_string(),
                start: mods_span.start,
                end: mods_span.end,
                edits: Vec::new(),
            });
        }
    }

    if owner_is_element && is_default_slot {
        let empty = match attr.value {
            None => true,
            Some(val) => is_empty_js(val.span.slice(source)),
        };
        if empty {
            out.push(Finding {
                rule: RULE_NAME,
                message: "'v-slot' directive on a custom element requires an attribute value."
                    .to_string(),
                start: attr_span.start,
                end: attr_span.end,
                edits: Vec::new(),
            });
        }
    }
}

struct ChildSlotEntry<'a> {
    attr_span: Span,
    normalized_name: &'a str,
    v_for_info: Option<VSlotVForInfo<'a>>,
}

struct VSlotVForInfo<'a> {
    rhs: &'a str,
    lhs_parts: Vec<&'a str>,
    used_vars: Vec<String>,
}

fn collect_slot_directives_on_children<'a>(
    root: &'a Root<'a>,
    owner_id: NodeId,
    source: &'a str,
) -> Vec<Vec<ChildSlotEntry<'a>>> {
    // Group child elements by `v-if` / `v-else-if` / `v-else` chains.
    let mut chains: Vec<Vec<&Element<'a>>> = Vec::new();
    for (_, node) in root.children(owner_id) {
        let NodeKind::Element(child) = &node.kind else {
            continue;
        };
        if has_v_pre(child, source) {
            chains.push(vec![child]);
            continue;
        }
        let is_continuation =
            get_directive(child, source, "else-if").is_some()
                || get_directive(child, source, "else").is_some();
        if is_continuation && let Some(last_chain) = chains.last_mut() {
            last_chain.push(child);
        } else {
            chains.push(vec![child]);
        }
    }

    let mut groups = Vec::new();
    for chain in chains {
        let mut group = Vec::new();
        for el in chain {
            if el.key != "template" || has_v_pre(el, source) {
                continue;
            }
            let Some(slot_attr) = el.attributes.iter().find(|a| is_directive(a, source, "slot"))
            else {
                continue;
            };
            let AttributeKind::Vue(dir) = &slot_attr.kind else {
                continue;
            };
            let v_for = get_directive(el, source, "for");
            group.push(ChildSlotEntry {
                attr_span: slot_attr.span(),
                normalized_name: normalized_slot_name(slot_attr, dir, source),
                v_for_info: v_for.and_then(|vf| extract_v_slot_v_for_info(dir, vf, source)),
            });
        }
        if !group.is_empty() {
            groups.push(group);
        }
    }
    groups
}

/// Split `v-slot` / `#` directive key into `(argument_without_modifiers, modifiers_span)`.
///
/// `oxc-htmlish-parser` intentionally leaves `dir.modifiers` empty for `v-slot`/`#` and keeps
/// `.foo.bar` attached to `dir.argument` (or `attr.name` for `v-slot.foo`). `vue/valid-v-slot`
/// follows `vue-eslint-parser` by treating dotted suffixes as modifiers.
fn split_slot_arg_and_modifiers(
    attr: &Attribute<'_>,
    dir: &VueDirective<'_>,
    source: &str,
) -> (Option<(Span, bool)>, Option<Span>) {
    let name_str = attr.name.slice(source);
    let base = attr.name.start;

    if let Some(arg) = dir.argument {
        let arg_str = arg.span.slice(source);
        let search_from = if arg.dynamic {
            arg_str.find(']').map_or(arg_str.len(), |idx| idx + 1)
        } else {
            0
        };
        if let Some(rel_dot) = arg_str[search_from..].find('.') {
            let dot_idx = search_from + rel_dot;
            let arg_end = arg.span.start + u32::try_from(dot_idx).unwrap_or(0);
            let mod_start = arg_end + 1;
            let mod_end = attr.name.end;
            let arg_part = (arg_end > arg.span.start).then_some((Span::new(arg.span.start, arg_end), arg.dynamic));
            let mods_part = (mod_start < mod_end).then_some(Span::new(mod_start, mod_end));
            return (arg_part, mods_part);
        }
        return (Some((arg.span, arg.dynamic)), None);
    }

    // No argument (e.g. `v-slot.foo` or `#.foo`).
    let dir_prefix_len = (dir.name.end - base) as usize;
    if let Some(tail) = name_str.get(dir_prefix_len..)
        && let Some(rel_dot) = tail.find('.')
    {
        let mod_start = base + u32::try_from(dir_prefix_len + rel_dot + 1).unwrap_or(0);
        let mod_end = attr.name.end;
        if mod_start < mod_end {
            return (None, Some(Span::new(mod_start, mod_end)));
        }
    }
    (None, None)
}

fn normalized_slot_name<'a>(
    attr: &Attribute<'a>,
    dir: &VueDirective<'a>,
    source: &'a str,
) -> &'a str {
    let Some(arg) = dir.argument else {
        return "default";
    };
    if dir.modifiers.is_empty() {
        arg.span.slice(source)
    } else {
        let key_end = dir.modifiers.last().map_or(attr.name.end, |m| m.end);
        let start = arg.span.start as usize;
        let end = (key_end as usize).min(source.len());
        if start <= end { &source[start..end] } else { arg.span.slice(source) }
    }
}

fn extract_v_slot_v_for_info<'a>(
    slot_dir: &VueDirective<'a>,
    v_for_attr: &Attribute<'a>,
    source: &'a str,
) -> Option<VSlotVForInfo<'a>> {
    let arg = slot_dir.argument?;
    if !arg.dynamic {
        return None;
    }
    let v_for_val = v_for_attr.value?.span.slice(source);
    let (lhs, rhs) = split_v_for_raw(v_for_val)?;
    let mut v_for_vars = Vec::new();
    extract_v_for_binding_names(lhs, &mut v_for_vars);
    if v_for_vars.is_empty() {
        return None;
    }

    let arg_expr = arg.span.slice(source).trim();
    let arg_expr = arg_expr
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(arg_expr);
    let arg_refs = collect_expression_references(arg_expr);

    let used_vars: Vec<String> =
        v_for_vars.into_iter().filter(|var| arg_refs.contains(var)).collect();
    if used_vars.is_empty() {
        return None;
    }

    let lhs_trimmed = lhs.trim();
    let lhs_inner = lhs_trimmed
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(lhs_trimmed);
    let lhs_parts = split_top_level_commas(lhs_inner);

    Some(VSlotVForInfo { rhs: rhs.trim(), lhs_parts, used_vars })
}

fn v_for_slot_infos_equal(a: &VSlotVForInfo<'_>, b: &VSlotVForInfo<'_>) -> bool {
    if a.used_vars.len() != b.used_vars.len() || !js_tokens_equal(a.rhs, b.rhs) {
        return false;
    }
    let mut checked = FxHashSet::default();
    let len = a.lhs_parts.len().min(b.lhs_parts.len());
    for idx in 0..len {
        let mut a_part_vars = Vec::new();
        let mut b_part_vars = Vec::new();
        extract_v_for_binding_names(a.lhs_parts[idx], &mut a_part_vars);
        extract_v_for_binding_names(b.lhs_parts[idx], &mut b_part_vars);
        let a_used = a.used_vars.iter().find(|v| a_part_vars.contains(v));
        let b_used = b.used_vars.iter().find(|v| b_part_vars.contains(v));
        match (a_used, b_used) {
            (Some(av), Some(bv)) => {
                if av != bv || !js_tokens_equal(a.lhs_parts[idx], b.lhs_parts[idx]) {
                    return false;
                }
                checked.insert(av.as_str());
            }
            (Some(_), None) | (None, Some(_)) => return false,
            (None, None) => {}
        }
    }
    a.used_vars
        .iter()
        .all(|v| checked.contains(v.as_str()) || b.used_vars.iter().any(|bv| bv == v))
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0u32;
    let mut start = 0;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(input[start..].trim());
    parts
}

fn is_using_scope_var(attr: &Attribute<'_>, dir: &VueDirective<'_>, source: &str) -> bool {
    let Some(arg) = dir.argument else {
        return false;
    };
    if !arg.dynamic {
        return false;
    }
    let Some(val) = attr.value else {
        return false;
    };
    let mut scope_vars = Vec::new();
    extract_slot_binding_names(val.span.slice(source), &mut scope_vars);
    if scope_vars.is_empty() {
        return false;
    }
    let arg_expr = arg.span.slice(source).trim();
    let arg_expr = arg_expr
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(arg_expr);
    let refs = collect_expression_references(arg_expr);
    scope_vars.iter().any(|var| refs.contains(var))
}
