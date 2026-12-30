//! `vue/no-v-model-argument` — disallow adding an argument to `v-model` on custom components.

use oxc_htmlish_parser::ast::{AttributeKind, NodeId, NodeKind, Root};

use crate::{
    Finding,
    sfc::{SfcDocument, has_v_pre, is_custom_component},
};

pub const RULE_NAME: &str = "vue/no-v-model-argument";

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
        if is_custom_component(element, source) {
            for attr in &element.attributes {
                if let AttributeKind::Vue(dir) = &attr.kind
                    && dir.name.slice(source) == "model"
                    && dir.argument.is_some()
                {
                    let span = attr.span();
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "'v-model' directives require no argument.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
            }
        }
        walk_children(root, id, source, out);
    }
}
