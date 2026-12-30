//! `vue/valid-template-root` — enforce valid `<template>` root element.

use oxc_htmlish_parser::ast::{AttributeKind, NodeKind};

use crate::{Finding, sfc::SfcDocument};

pub const RULE_NAME: &str = "vue/valid-template-root";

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
    let template_node = &root[template_id];
    let NodeKind::Element(template_el) = &template_node.kind else {
        return;
    };

    let has_src = template_el.attributes.iter().any(|attr| {
        matches!(attr.kind, AttributeKind::Plain) && attr.name.slice(doc.source) == "src"
    });

    let mut non_empty_children = Vec::new();
    for (_, child_node) in root.children(template_id) {
        if matches!(child_node.kind, NodeKind::Comment(_)) {
            continue;
        }
        if !child_node.span.slice(doc.source).trim().is_empty() {
            non_empty_children.push(child_node.span);
        }
    }

    if has_src && !non_empty_children.is_empty() {
        for span in non_empty_children {
            out.push(Finding {
                rule: RULE_NAME,
                message: "The template root with 'src' attribute is required to be empty."
                    .to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    } else if !has_src && non_empty_children.is_empty() {
        out.push(Finding {
            rule: RULE_NAME,
            message: "The template requires a child element.".to_string(),
            start: template_node.span.start,
            end: template_node.span.end,
            edits: Vec::new(),
        });
    }
}
