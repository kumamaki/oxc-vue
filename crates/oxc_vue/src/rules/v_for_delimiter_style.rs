//! `vue/v-for-delimiter-style` — enforce `in` or `of` in `v-for` directives.

use oxc_htmlish_parser::ast::{AttributeKind, NodeId, NodeKind, Root};
use serde::Deserialize;

use crate::{
    Edit, Finding,
    expr::find_v_for_delimiter,
    sfc::{SfcDocument, has_v_pre},
};

pub const RULE_NAME: &str = "vue/v-for-delimiter-style";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VForDelimiterStyle {
    #[default]
    In,
    Of,
}

impl VForDelimiterStyle {
    const fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Of => "of",
        }
    }
}

pub fn check(doc: &SfcDocument<'_>, style: VForDelimiterStyle, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, style, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    style: VForDelimiterStyle,
    out: &mut Vec<Finding>,
) {
    let preferred = style.as_str();
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        for attr in &element.attributes {
            let AttributeKind::Vue(dir) = &attr.kind else {
                continue;
            };
            if dir.name.slice(source) != "for" {
                continue;
            }
            let Some(val) = attr.value else {
                continue;
            };
            let raw = val.span.slice(source);

            let (op_start, op_end, used) = if let Some(vfor) = &dir.for_expression {
                let op = vfor.operator.slice(source);
                (vfor.operator.start, vfor.operator.end, op)
            } else if let Some((rel_start, rel_end, op)) = find_v_for_delimiter(raw) {
                let start = val.span.start + u32::try_from(rel_start).unwrap_or(0);
                let end = val.span.start + u32::try_from(rel_end).unwrap_or(0);
                (start, end, op)
            } else {
                continue;
            };

            if used == preferred {
                continue;
            }

            let leading_ws = raw.len() - raw.trim_start().len();
            let trimmed_end = raw.trim_end().len();
            let report_start = val.span.start + u32::try_from(leading_ws).unwrap_or(0);
            let report_end = val.span.start + u32::try_from(trimmed_end).unwrap_or(0);

            out.push(Finding {
                rule: RULE_NAME,
                message: format!("Expected '{preferred}' instead of '{used}' in 'v-for'."),
                start: report_start,
                end: report_end,
                edits: vec![Edit { start: op_start, end: op_end, text: preferred.to_string() }],
            });
        }

        walk_children(root, id, source, style, out);
    }
}
