//! `vue/valid-attribute-name` — require valid XML/HTML attribute names on non-component elements.

use oxc_htmlish_parser::ast::{AttributeKind, NodeId, NodeKind, Root};

use crate::{
    Finding,
    sfc::{SfcDocument, has_v_pre, is_custom_component},
};

pub const RULE_NAME: &str = "vue/valid-attribute-name";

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
        if !is_custom_component(element, source) {
            for attr in &element.attributes {
                match &attr.kind {
                    AttributeKind::Plain => {
                        let name = attr.name.slice(source);
                        if !is_valid_xml_name(name) {
                            let span = attr.span();
                            out.push(Finding {
                                rule: RULE_NAME,
                                message: format!("Attribute name {name} is not valid."),
                                start: span.start,
                                end: span.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                    AttributeKind::Vue(dir) => {
                        if matches!(dir.name.slice(source), "bind" | ":" | ".")
                            && let Some(arg) = dir.argument
                            && !arg.dynamic
                        {
                            let arg_name = arg.span.slice(source);
                            if !is_valid_xml_name(arg_name) {
                                let span = attr.span();
                                out.push(Finding {
                                    rule: RULE_NAME,
                                    message: format!("Attribute name {arg_name} is not valid."),
                                    start: span.start,
                                    end: span.end,
                                    edits: Vec::new(),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        walk_children(root, id, source, out);
    }
}

/// XML 1.0 Fifth Edition `Name` production (`NameStartChar (NameChar)*`),
/// matching `xml-name-validator`'s `name()`.
fn is_valid_xml_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    is_xml_name_start_char(first) && chars.all(is_xml_name_char)
}

fn is_xml_name_start_char(ch: char) -> bool {
    matches!(
        ch,
        ':' | 'A'..='Z'
            | '_'
            | 'a'..='z'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}'
    )
}

fn is_xml_name_char(ch: char) -> bool {
    is_xml_name_start_char(ch)
        || matches!(
            ch,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}'
        )
}
