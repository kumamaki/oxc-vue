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

    // Filter out `v-bind="obj"` when ignored or surrounded by bindings/attributes.
    let filtered_indices: Vec<usize> = (0..attrs.len())
        .filter(|&i| {
            let attr = &attrs[i];
            if options.ignore_v_bind_object && is_v_bind_object(attr, source) {
                return false;
            }
            if is_v_bind_object(attr, source) {
                let prev_is_binding =
                    i > 0 && is_attr_or_bind_or_model(&attrs[i - 1], source);
                let next_is_binding =
                    i + 1 < attrs.len() && is_attr_or_bind_or_model(&attrs[i + 1], source);
                if prev_is_binding || next_is_binding {
                    return false;
                }
            }
            true
        })
        .collect();

    let mut items: Vec<(usize, usize)> = Vec::new();
    for (f_idx, &orig_idx) in filtered_indices.iter().enumerate() {
        if let Some(pos) =
            get_position_from_filtered(f_idx, &filtered_indices, element, attrs, source, options)
        {
            items.push((orig_idx, pos));
        }
    }

    if items.len() <= 1 {
        return;
    }

    let (mut prev_idx, mut prev_pos) = items[0];
    for &(curr_idx, curr_pos) in &items[1..] {
        let mut is_valid = prev_pos <= curr_pos;
        if is_valid && prev_pos == curr_pos {
            let mut sorted_by_len = false;
            if options.sort_line_length {
                let prev_len = attrs[prev_idx].span().slice(source).len();
                let curr_len = attrs[curr_idx].span().slice(source).len();
                if prev_len != curr_len {
                    is_valid = prev_len < curr_len;
                    sorted_by_len = true;
                }
            }
            if options.alphabetical && !sorted_by_len {
                is_valid = is_alphabetical(&attrs[prev_idx], &attrs[curr_idx], source);
            }
        }
        if is_valid {
            prev_idx = curr_idx;
            prev_pos = curr_pos;
        } else {
            report_issue(attrs, curr_idx, prev_idx, source, out);
        }
    }
}

fn get_position_from_filtered(
    f_idx: usize,
    filtered_indices: &[usize],
    element: &Element<'_>,
    attrs: &[Attribute<'_>],
    source: &str,
    options: &AttributesOrderOptions,
) -> Option<usize> {
    let attr = &attrs[filtered_indices[f_idx]];
    if is_v_bind_object(attr, source) {
        for next_f in f_idx + 1..filtered_indices.len() {
            let next_attr = &attrs[filtered_indices[next_f]];
            if is_attr_or_bind_or_model(next_attr, source) && !is_v_bind_object(next_attr, source)
            {
                return get_position_from_filtered(
                    next_f,
                    filtered_indices,
                    element,
                    attrs,
                    source,
                    options,
                );
            }
        }
    }
    let kind = get_attribute_type(element, attr, source);
    options.positions.get(kind).copied()
}

fn report_issue(
    attrs: &[Attribute<'_>],
    curr_idx: usize,
    prev_idx: usize,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let curr = &attrs[curr_idx];
    let prev = &attrs[prev_idx];
    let curr_key = curr.name.slice(source);
    let prev_key = prev.name.slice(source);

    let prev_slice_indices: Vec<usize> = (prev_idx..curr_idx).collect();
    let mut move_indices: Vec<usize> = vec![curr_idx];
    for &idx in &prev_slice_indices {
        let move_up = if is_v_bind_object(curr, source) {
            is_attr_or_bind_or_model(&attrs[idx], source)
        } else {
            is_attr_or_bind_or_model(curr, source) && is_v_bind_object(&attrs[idx], source)
        };
        if move_up {
            move_indices.insert(0, idx);
        } else {
            move_indices.push(idx);
        }
    }

    let mut before_indices = prev_slice_indices.clone();
    before_indices.push(curr_idx);
    let override_changed = is_v_bind_override_changed(&before_indices, &move_indices, attrs, source);

    let edits = if override_changed {
        Vec::new()
    } else {
        move_indices
            .iter()
            .enumerate()
            .map(|(i, &src_idx)| {
                let target_idx = prev_slice_indices.get(i).copied().unwrap_or(curr_idx);
                let target_span = attrs[target_idx].span();
                Edit {
                    start: target_span.start,
                    end: target_span.end,
                    text: attrs[src_idx].span().slice(source).to_string(),
                }
            })
            .collect()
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
