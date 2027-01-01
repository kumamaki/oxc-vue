//! `vue/attributes-order` (wire ID `vue/attribute-order`) — enforce ordering of attributes.

use oxc_htmlish_parser::ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Root};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
};

pub const RULE_NAME: &str = "vue/attributes-order";

const OTHER_ATTRS: &[&str] = &["ATTR_DYNAMIC", "ATTR_STATIC", "ATTR_SHORTHAND_BOOL"];

#[derive(Debug, Clone)]
pub struct AttributesOrderOptions {
    pub positions: FxHashMap<String, usize>,
    pub alphabetical: bool,
    pub sort_line_length: bool,
    pub ignore_v_bind_object: bool,
}

impl Default for AttributesOrderOptions {
    fn default() -> Self {
        let default_order: &[&[&str]] = &[
            &["DEFINITION"],
            &["LIST_RENDERING"],
            &["CONDITIONALS"],
            &["RENDER_MODIFIERS"],
            &["GLOBAL"],
            &["UNIQUE", "SLOT"],
            &["TWO_WAY_BINDING"],
            &["OTHER_DIRECTIVES"],
            OTHER_ATTRS,
            &["EVENTS"],
            &["CONTENT"],
        ];
        let mut positions = FxHashMap::default();
        for (idx, group) in default_order.iter().enumerate() {
            for &name in *group {
                positions.insert(name.to_string(), idx);
            }
        }
        Self {
            positions,
            alphabetical: false,
            sort_line_length: false,
            ignore_v_bind_object: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum OrderEntry {
    One(String),
    Group(Vec<String>),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawAttributesOrderOptions {
    order: Option<Vec<OrderEntry>>,
    alphabetical: bool,
    sort_line_length: bool,
    ignore_v_bind_object: bool,
}

impl AttributesOrderOptions {
    /// Parse ESLint options `[{ order?, alphabetical?, sortLineLength?, ignoreVBindObject? }]`.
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
        let parsed: RawAttributesOrderOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let Some(order) = parsed.order else {
            return Ok(Self {
                alphabetical: parsed.alphabetical,
                sort_line_length: parsed.sort_line_length,
                ignore_v_bind_object: parsed.ignore_v_bind_object,
                ..Self::default()
            });
        };

        let mut groups: Vec<Vec<String>> = order
            .into_iter()
            .map(|entry| match entry {
                OrderEntry::One(s) => vec![s],
                OrderEntry::Group(v) => v,
            })
            .collect();

        for attr in groups.iter().flatten() {
            if !matches!(
                attr.as_str(),
                "DEFINITION"
                    | "LIST_RENDERING"
                    | "CONDITIONALS"
                    | "RENDER_MODIFIERS"
                    | "GLOBAL"
                    | "UNIQUE"
                    | "SLOT"
                    | "TWO_WAY_BINDING"
                    | "OTHER_DIRECTIVES"
                    | "ATTR_DYNAMIC"
                    | "ATTR_STATIC"
                    | "ATTR_SHORTHAND_BOOL"
                    | "OTHER_ATTR"
                    | "EVENTS"
                    | "CONTENT"
            ) {
                return Err(format!("Unknown attribute order group '{attr}'."));
            }
        }

        let has_other_attr = groups.iter().flatten().any(|s| s == "OTHER_ATTR");
        if has_other_attr {
            for attr in groups.iter().flatten() {
                if OTHER_ATTRS.contains(&attr.as_str()) {
                    return Err(format!("Value \"OTHER_ATTR\" is not allowed with \"{attr}\"."));
                }
            }
            for group in &mut groups {
                if group.iter().any(|s| s == "OTHER_ATTR") {
                    group.retain(|s| s != "OTHER_ATTR");
                    for &other in OTHER_ATTRS {
                        group.push(other.to_string());
                    }
                }
            }
        }

        let mut positions = FxHashMap::default();
        for (idx, group) in groups.into_iter().enumerate() {
            for name in group {
                positions.insert(name, idx);
            }
        }

        Ok(Self {
            positions,
            alphabetical: parsed.alphabetical,
            sort_line_length: parsed.sort_line_length,
            ignore_v_bind_object: parsed.ignore_v_bind_object,
        })
    }
}

pub fn check(doc: &SfcDocument<'_>, options: &AttributesOrderOptions, out: &mut Vec<Finding>) {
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
    options: &AttributesOrderOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        check_element(element, source, options, out);
        walk_children(root, id, source, options, out);
    }
}

fn check_element(
    element: &Element<'_>,
    source: &str,
    options: &AttributesOrderOptions,
    out: &mut Vec<Finding>,
) {
    let attrs = &element.attributes;
    if attrs.len() <= 1 {
        return;
    }

    let initial_order: Vec<usize> = (0..attrs.len()).collect();
    let initial_inversions = find_inversions(element, attrs, &initial_order, source, options);
    if initial_inversions.is_empty() {
        return;
    }

    // Oxlint applies fixes in a single pass, so simulate ESLint's pairwise moves to a fixed point
    // on the attribute index permutation and emit the converged reorder in one shot.
    let mut final_order = initial_order;
    let max_steps = attrs.len().saturating_mul(attrs.len()).min(10_000);
    for _ in 0..max_steps {
        let step = find_inversions(element, attrs, &final_order, source, options)
            .into_iter()
            .find_map(|(prev_slot, curr_slot)| {
                compute_step_move(attrs, &final_order, prev_slot, curr_slot, source)
                    .map(|moved| (prev_slot, curr_slot, moved))
            });
        let Some((prev_slot, curr_slot, moved)) = step else {
            break;
        };
        final_order[prev_slot..=curr_slot].copy_from_slice(&moved);
    }

    // Partition `final_order` into minimal closed permutation blocks `[start..=end]` so disjoint
    // attribute swaps on the same element emit non-overlapping fixes.
    let mut slot_of = vec![0usize; attrs.len()];
    let mut block_of = vec![(0usize, 0usize); attrs.len()];
    let mut block_start = 0usize;
    let mut max_seen = 0usize;
    for (slot, &orig_idx) in final_order.iter().enumerate() {
        slot_of[orig_idx] = slot;
        max_seen = max_seen.max(orig_idx);
        if max_seen == slot {
            for &member in &final_order[block_start..=slot] {
                block_of[member] = (block_start, slot);
            }
            block_start = slot + 1;
        }
    }

    for (prev_idx, curr_idx) in initial_inversions {
        let curr = &attrs[curr_idx];
        let prev = &attrs[prev_idx];
        let curr_key = curr.name.slice(source);
        let prev_key = prev.name.slice(source);

        let edits = if slot_of[curr_idx] < slot_of[prev_idx] {
            let (b_start, b_end) = block_of[curr_idx];
            (b_start..=b_end)
                .filter(|&slot| final_order[slot] != slot)
                .map(|slot| {
                    let target_span = attrs[slot].span();
                    Edit {
                        start: target_span.start,
                        end: target_span.end,
                        text: attrs[final_order[slot]].span().slice(source).to_string(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let span = curr.span();
        out.push(Finding {
            rule: RULE_NAME,
            message: format!("Attribute \"{curr_key}\" should go before \"{prev_key}\"."),
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

fn find_inversions(
    element: &Element<'_>,
    attrs: &[Attribute<'_>],
    order: &[usize],
    source: &str,
    options: &AttributesOrderOptions,
) -> Vec<(usize, usize)> {
    // Filter out `v-bind="obj"` when ignored or surrounded by bindings/attributes.
    let filtered_slots: Vec<usize> = (0..order.len())
        .filter(|&slot| {
            let attr = &attrs[order[slot]];
            if options.ignore_v_bind_object && is_v_bind_object(attr, source) {
                return false;
            }
            if is_v_bind_object(attr, source) {
                let prev_is_binding =
                    slot > 0 && is_attr_or_bind_or_model(&attrs[order[slot - 1]], source);
                let next_is_binding = slot + 1 < order.len()
                    && is_attr_or_bind_or_model(&attrs[order[slot + 1]], source);
                if prev_is_binding || next_is_binding {
                    return false;
                }
            }
            true
        })
        .collect();

    let mut items: Vec<(usize, usize)> = Vec::with_capacity(filtered_slots.len());
    for (f_idx, &slot) in filtered_slots.iter().enumerate() {
        if let Some(pos) = get_position_from_filtered(
            f_idx,
            &filtered_slots,
            element,
            attrs,
            order,
            source,
            options,
        ) {
            items.push((slot, pos));
        }
    }

    if items.len() <= 1 {
        return Vec::new();
    }

    let mut inversions = Vec::new();
    let (mut prev_slot, mut prev_pos) = items[0];
    for &(curr_slot, curr_pos) in &items[1..] {
        let mut is_valid = prev_pos <= curr_pos;
        if is_valid && prev_pos == curr_pos {
            let prev_attr = &attrs[order[prev_slot]];
            let curr_attr = &attrs[order[curr_slot]];
            let mut sorted_by_len = false;
            if options.sort_line_length {
                let prev_len = prev_attr.span().slice(source).len();
                let curr_len = curr_attr.span().slice(source).len();
                if prev_len != curr_len {
                    is_valid = prev_len < curr_len;
                    sorted_by_len = true;
                }
            }
            if options.alphabetical && !sorted_by_len {
                is_valid = is_alphabetical(prev_attr, curr_attr, source);
            }
        }
        if is_valid {
            prev_slot = curr_slot;
            prev_pos = curr_pos;
        } else {
            inversions.push((prev_slot, curr_slot));
        }
    }
    inversions
}

fn get_position_from_filtered(
    f_idx: usize,
    filtered_slots: &[usize],
    element: &Element<'_>,
    attrs: &[Attribute<'_>],
    order: &[usize],
    source: &str,
    options: &AttributesOrderOptions,
) -> Option<usize> {
    let attr = &attrs[order[filtered_slots[f_idx]]];
    if is_v_bind_object(attr, source) {
        for next_f in f_idx + 1..filtered_slots.len() {
            let next_attr = &attrs[order[filtered_slots[next_f]]];
            if is_attr_or_bind_or_model(next_attr, source) && !is_v_bind_object(next_attr, source) {
                return get_position_from_filtered(
                    next_f,
                    filtered_slots,
                    element,
                    attrs,
                    order,
                    source,
                    options,
                );
            }
        }
    }
    let kind = get_attribute_type(element, attr, source);
    options.positions.get(kind).copied()
}

fn compute_step_move(
    attrs: &[Attribute<'_>],
    order: &[usize],
    prev_slot: usize,
    curr_slot: usize,
    source: &str,
) -> Option<Vec<usize>> {
    let curr_orig = order[curr_slot];
    let curr = &attrs[curr_orig];
    let before = &order[prev_slot..=curr_slot];

    let mut move_indices: Vec<usize> = Vec::with_capacity(before.len());
    move_indices.push(curr_orig);
    for &orig_idx in &order[prev_slot..curr_slot] {
        let move_up = if is_v_bind_object(curr, source) {
            is_attr_or_bind_or_model(&attrs[orig_idx], source)
        } else {
            is_attr_or_bind_or_model(curr, source) && is_v_bind_object(&attrs[orig_idx], source)
        };
        if move_up {
            move_indices.insert(0, orig_idx);
        } else {
            move_indices.push(orig_idx);
        }
    }

    (!is_v_bind_override_changed(before, &move_indices, attrs, source)).then_some(move_indices)
}

fn is_v_bind_override_changed(
    before: &[usize],
    after: &[usize],
    attrs: &[Attribute<'_>],
    source: &str,
) -> bool {
    for (vb_before_pos, &vb_idx) in before.iter().enumerate() {
        if !is_v_bind_object(&attrs[vb_idx], source) {
            continue;
        }
        let Some(vb_after_pos) = after.iter().position(|&x| x == vb_idx) else {
            continue;
        };
        for (a_before_pos, &a_idx) in before.iter().enumerate() {
            if !is_attr_or_bind_or_model(&attrs[a_idx], source)
                || is_v_bind_object(&attrs[a_idx], source)
            {
                continue;
            }
            let Some(a_after_pos) = after.iter().position(|&x| x == a_idx) else {
                continue;
            };
            if (a_before_pos < vb_before_pos) != (a_after_pos < vb_after_pos) {
                return true;
            }
        }
    }
    false
}

fn is_v_bind(attr: &Attribute<'_>, source: &str) -> bool {
    matches!(
        &attr.kind,
        AttributeKind::Vue(dir) if matches!(dir.name.slice(source), "bind" | ":" | ".")
    )
}

fn is_v_model(attr: &Attribute<'_>, source: &str) -> bool {
    matches!(&attr.kind, AttributeKind::Vue(dir) if dir.name.slice(source) == "model")
}

fn is_v_bind_object(attr: &Attribute<'_>, source: &str) -> bool {
    matches!(
        &attr.kind,
        AttributeKind::Vue(dir)
            if matches!(dir.name.slice(source), "bind" | ":" | ".") && dir.argument.is_none()
    )
}

fn is_attr_or_bind_or_model(attr: &Attribute<'_>, source: &str) -> bool {
    matches!(attr.kind, AttributeKind::Plain) || is_v_bind(attr, source) || is_v_model(attr, source)
}

fn get_attribute_type(element: &Element<'_>, attr: &Attribute<'_>, source: &str) -> &'static str {
    let prop_name = match &attr.kind {
        AttributeKind::Vue(dir) => {
            let canon = canonical_directive_name(dir.name.slice(source));
            if canon != "bind" {
                return match canon {
                    "for" => "LIST_RENDERING",
                    "if" | "else-if" | "else" | "show" | "cloak" => "CONDITIONALS",
                    "pre" | "once" => "RENDER_MODIFIERS",
                    "model" => "TWO_WAY_BINDING",
                    "on" => "EVENTS",
                    "html" | "text" => "CONTENT",
                    "slot" => "SLOT",
                    "is" => "DEFINITION",
                    _ => "OTHER_DIRECTIVES",
                };
            }
            dir.argument.and_then(|a| (!a.dynamic).then(|| a.span.slice(source))).unwrap_or("")
        }
        AttributeKind::Plain => attr.name.slice(source),
        _ => "",
    };

    match prop_name {
        "is" => "DEFINITION",
        "id" => "GLOBAL",
        "ref" | "key" => "UNIQUE",
        "slot" | "slot-scope" => "SLOT",
        "scope" if element.key == "template" => "SLOT",
        _ => {
            if is_v_bind(attr, source) {
                "ATTR_DYNAMIC"
            } else if attr.value.is_none() {
                "ATTR_SHORTHAND_BOOL"
            } else {
                "ATTR_STATIC"
            }
        }
    }
}

fn get_attribute_sort_name(attr: &Attribute<'_>, source: &str) -> String {
    match &attr.kind {
        AttributeKind::Vue(dir) => {
            let canon = canonical_directive_name(dir.name.slice(source));
            if canon == "bind" {
                return dir.argument.map_or_else(String::new, |a| a.span.slice(source).to_string());
            }
            let mut text = format!("v-{canon}");
            if let Some(arg) = dir.argument {
                text.push(':');
                text.push_str(arg.span.slice(source));
            }
            for &m in &dir.modifiers {
                text.push('.');
                text.push_str(m.slice(source));
            }
            text
        }
        AttributeKind::Plain => attr.name.slice(source).to_string(),
        _ => String::new(),
    }
}

fn is_alphabetical(prev: &Attribute<'_>, curr: &Attribute<'_>, source: &str) -> bool {
    let prev_name = get_attribute_sort_name(prev, source);
    let curr_name = get_attribute_sort_name(curr, source);
    if prev_name == curr_name {
        return !is_v_bind(prev, source) || is_v_bind(curr, source);
    }
    prev_name < curr_name
}

#[cfg(test)]
mod tests {
    use crate::{Edit, VueLinter};

    /// Apply one pass of non-overlapping finding edits, mirroring `oxc_linter::Fixer::fix`.
    fn apply_single_pass_fixes(source: &str, linter: &VueLinter) -> String {
        let mut merged: Vec<(u32, u32, String)> = linter
            .lint(source, "App.vue")
            .into_iter()
            .filter(|f| !f.edits.is_empty())
            .map(|f| merge_edits(source, &f.edits))
            .collect();
        merged.sort_unstable_by_key(|(start, end, _)| (*start, *end));

        let mut output = String::with_capacity(source.len());
        let mut last_pos: u32 = 0;
        let mut fixed = false;
        for (start, end, text) in merged {
            if fixed && last_pos >= start {
                continue;
            }
            fixed = true;
            output.push_str(&source[last_pos as usize..start as usize]);
            output.push_str(&text);
            last_pos = end;
        }
        output.push_str(&source[last_pos as usize..]);
        output
    }

    fn merge_edits(source: &str, edits: &[Edit]) -> (u32, u32, String) {
        let mut sorted: Vec<&Edit> = edits.iter().collect();
        sorted.sort_unstable_by_key(|e| (e.start, e.end));
        let first_start = sorted[0].start;
        let last_end = sorted.last().map_or(first_start, |e| e.end);
        let mut merged = String::new();
        let mut cursor = first_start;
        for edit in sorted {
            assert!(edit.start >= cursor, "overlapping edits inside single finding");
            merged.push_str(&source[cursor as usize..edit.start as usize]);
            merged.push_str(&edit.text);
            cursor = edit.end;
        }
        (first_start, last_end, merged)
    }

    #[test]
    fn single_pass_fix_converges_and_preserves_v_bind_safety() {
        let linter = VueLinter::new(&["vue/attributes-order".to_string()], &[]);
        let cases: &[(&str, &str, usize)] = &[
            // Single attribute moving past multiple same-group predecessors.
            (
                r#"<template><Foo class="a" :b="1" :c="2" v-model="x" /></template>"#,
                r#"<template><Foo v-model="x" class="a" :b="1" :c="2" /></template>"#,
                0,
            ),
            // Multi-line layout preserves indentation and newlines between slots.
            (
                "<template>\n  <Foo\n    class=\"a\"\n    :b=\"1\"\n    :c=\"2\"\n    v-model=\"x\"\n  />\n</template>",
                "<template>\n  <Foo\n    v-model=\"x\"\n    class=\"a\"\n    :b=\"1\"\n    :c=\"2\"\n  />\n</template>",
                0,
            ),
            // Fully reversed attribute list converges in one pass.
            (
                r#"<template><Foo @click="fn" :b="1" v-model="x" id="root" /></template>"#,
                r#"<template><Foo id="root" v-model="x" :b="1" @click="fn" /></template>"#,
                0,
            ),
            // Disjoint swaps on one element emit non-overlapping block fixes.
            (
                r#"<template><Foo id="root" v-if="ok" @click="fn" :a="1" /></template>"#,
                r#"<template><Foo v-if="ok" id="root" :a="1" @click="fn" /></template>"#,
                0,
            ),
            // Unsafe v-bind object override is never crossed; safe moves on the same element still apply.
            (
                r#"<template><Foo :a="1" v-bind="obj" v-model="x" /></template>"#,
                r#"<template><Foo :a="1" v-bind="obj" v-model="x" /></template>"#,
                1,
            ),
            (
                r#"<template><Foo :a="1" v-bind="obj" v-model="x" @click="fn" v-if="ok" /></template>"#,
                r#"<template><Foo v-if="ok" :a="1" v-bind="obj" v-model="x" @click="fn" /></template>"#,
                1,
            ),
            // Stops safely right after v-bind="obj" without crossing it.
            (
                r#"<template><Foo class="a" :b="1" v-bind="obj" :c="2" v-model="x" /></template>"#,
                r#"<template><Foo class="a" :b="1" v-bind="obj" v-model="x" :c="2" /></template>"#,
                1,
            ),
        ];

        for &(input, expected, expected_remaining) in cases {
            let fixed = apply_single_pass_fixes(input, &linter);
            assert_eq!(fixed, expected, "input: {input}");
            let remaining = linter.lint(&fixed, "App.vue");
            assert_eq!(
                remaining.len(),
                expected_remaining,
                "remaining findings for {fixed}: {remaining:?}"
            );
        }
    }
}
