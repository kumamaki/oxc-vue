//! `vue/static-class-names-order` — enforce alphabetical ordering of static `class` names.

use std::cmp::Ordering;

use oxc_htmlish_parser::ast::{AttributeKind, NodeId, NodeKind, Quote, Root};

use crate::{
    Edit, Finding,
    sfc::{SfcDocument, has_v_pre},
};

pub const RULE_NAME: &str = "vue/static-class-names-order";

pub fn check(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, out);
}

fn walk_children(root: &Root<'_>, parent: NodeId, source: &str, out: &mut Vec<Finding>) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        for attr in &element.attributes {
            if !matches!(attr.kind, AttributeKind::Plain) || attr.name.slice(source) != "class" {
                continue;
            }
            let Some(val) = attr.value else {
                continue;
            };
            let raw = val.span.slice(source);
            let sorted = sort_class_list(raw);
            if raw != sorted {
                let span = attr.span();
                let quote_len = u32::from(val.quote != Quote::None);
                let fix_start = val.span.start.saturating_sub(quote_len);
                let fix_end = val.span.end + quote_len;
                out.push(Finding {
                    rule: RULE_NAME,
                    message: "Classes should be ordered alphabetically.".to_string(),
                    start: span.start,
                    end: span.end,
                    edits: vec![Edit {
                        start: fix_start,
                        end: fix_end,
                        text: format!("\"{sorted}\""),
                    }],
                });
            }
        }
        walk_children(root, id, source, out);
    }
}

/// Mirror `eslint-plugin-vue`'s `classList.split(/(\s+)/)` + `localeCompare` sort.
fn sort_class_list(raw: &str) -> String {
    let divider = first_whitespace_run(raw).unwrap_or("");
    let mut classes: Vec<&str> = raw.split_whitespace().collect();
    classes.sort_by(|a, b| locale_cmp(a, b));
    classes.join(divider)
}

fn first_whitespace_run(s: &str) -> Option<&str> {
    let start = s.find(char::is_whitespace)?;
    let rest = &s[start..];
    let len = rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len());
    Some(&rest[..len])
}

/// Approximate JS `String.prototype.localeCompare` (en-US UCA):
/// primary: punctuation < digits < case-folded letters;
/// secondary: lowercase before uppercase (`'a' < 'A'`);
/// tertiary: standard code-point order.
fn locale_cmp(a: &str, b: &str) -> Ordering {
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ord = primary_key(ca).cmp(&primary_key(cb));
        if ord != Ordering::Equal {
            return ord;
        }
    }
    let len_ord = a.chars().count().cmp(&b.chars().count());
    if len_ord != Ordering::Equal {
        return len_ord;
    }
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ord = secondary_key(ca).cmp(&secondary_key(cb));
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.cmp(b)
}

fn primary_key(ch: char) -> (u8, u32) {
    match ch {
        '_' => (0, 0),
        '-' => (0, 1),
        c if c.is_ascii_punctuation() => (0, u32::from(c) + 2),
        '0'..='9' => (1, u32::from(ch)),
        'A'..='Z' => (2, u32::from(ch.to_ascii_lowercase())),
        'a'..='z' => (2, u32::from(ch)),
        c => (3, c.to_lowercase().next().map_or(u32::from(c), u32::from)),
    }
}

fn secondary_key(ch: char) -> u8 {
    u8::from(ch.is_uppercase())
}
