//! `vue/valid-v-model` — enforce valid `v-model` directives.

use oxc_allocator::Allocator;
use oxc_ast::ast::Expression;
use oxc_htmlish_parser::ast::{AttributeKind, Element, NodeId, NodeKind, Root};
use oxc_span::GetSpan;
use phf::{Set, phf_set};

use crate::{
    Finding,
    expr::{
        extract_slot_binding_names, extract_v_for_binding_names, is_assignable_lhs,
        is_maybe_null_object_member, is_optional_chain_member, parse_expression, split_v_for_raw,
        unwrap_parens,
    },
    sfc::{SfcDocument, get_plain_attr, has_v_pre, is_custom_component},
};

pub const RULE_NAME: &str = "vue/valid-v-model";

static VALID_MODIFIERS: Set<&'static str> = phf_set! {
    "lazy", "number", "trim",
};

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
    let mut scoped_vars: Vec<Vec<String>> = Vec::new();
    walk_children(root, template_id, doc.source, &mut scoped_vars, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    scoped_vars: &mut Vec<Vec<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let own_vars = collect_element_variables(element, source);
        let pushed = !own_vars.is_empty();
        if pushed {
            scoped_vars.push(own_vars);
        }

        for attr in &element.attributes {
            let AttributeKind::Vue(dir) = &attr.kind else {
                continue;
            };
            if dir.name.slice(source) != "model" {
                continue;
            }
            check_v_model(element, attr, dir, source, scoped_vars, out);
        }

        walk_children(root, id, source, scoped_vars, out);

        if pushed {
            scoped_vars.pop();
        }
    }
}

fn check_v_model(
    element: &Element<'_>,
    attr: &oxc_htmlish_parser::ast::Attribute<'_>,
    dir: &oxc_htmlish_parser::ast::VueDirective<'_>,
    source: &str,
    scoped_vars: &[Vec<String>],
    out: &mut Vec<Finding>,
) {
    let attr_span = attr.span();
    let custom = is_custom_component(element, source);

    if !is_valid_element(element, custom) {
        out.push(Finding {
            rule: RULE_NAME,
            message: format!("'v-model' directives aren't supported on <{}> elements.", element.key),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if element.key == "input"
        && get_plain_attr(element, source, "type")
            .and_then(|a| a.value)
            .is_some_and(|v| v.span.slice(source) == "file")
    {
        out.push(Finding {
            rule: RULE_NAME,
            message: "'v-model' directives don't support 'file' input type.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
    }

    if !custom {
        if let Some(arg) = dir.argument {
            out.push(Finding {
                rule: RULE_NAME,
                message: "'v-model' directives require no argument.".to_string(),
                start: arg.span.start,
                end: arg.span.end,
                edits: Vec::new(),
            });
        }
        for &modifier in &dir.modifiers {
            let name = modifier.slice(source);
            if !VALID_MODIFIERS.contains(name) {
                out.push(Finding {
                    rule: RULE_NAME,
                    message: format!("'v-model' directives don't support the modifier '{name}'."),
                    start: modifier.start,
                    end: modifier.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    let Some(val) = attr.value else {
        out.push(Finding {
            rule: RULE_NAME,
            message: "'v-model' directives require an attribute value.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
        return;
    };

    let raw = val.span.slice(source);
    if raw.trim().is_empty() {
        out.push(Finding {
            rule: RULE_NAME,
            message: "'v-model' directives require an attribute value.".to_string(),
            start: attr_span.start,
            end: attr_span.end,
            edits: Vec::new(),
        });
        return;
    }

    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, trimmed) else {
        return;
    };
    let expr_span = unwrap_parens(&expr).span();
    let start = val.span.start + u32::try_from(leading_ws).unwrap_or(0) + expr_span.start;
    let end = val.span.start + u32::try_from(leading_ws).unwrap_or(0) + expr_span.end;

    if is_optional_chain_member(&expr) {
        out.push(Finding {
            rule: RULE_NAME,
            message: "Optional chaining cannot appear in 'v-model' directives.".to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    } else if !is_assignable_lhs(&expr) {
        out.push(Finding {
            rule: RULE_NAME,
            message: "'v-model' directives require the attribute value which is valid as LHS."
                .to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    } else if is_maybe_null_object_member(&expr) {
        out.push(Finding {
            rule: RULE_NAME,
            message: "'v-model' directive has potential null object property access.".to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    }

    if let Expression::Identifier(ident) = unwrap_parens(&expr) {
        let var_name = ident.name.as_str();
        if scoped_vars.iter().rev().any(|scope| scope.iter().any(|name| name == var_name)) {
            out.push(Finding {
                rule: RULE_NAME,
                message: format!(
                    "'v-model' directives cannot update the iteration variable '{var_name}' itself."
                ),
                start,
                end,
                edits: Vec::new(),
            });
        }
    }
}

fn is_valid_element(element: &Element<'_>, is_custom: bool) -> bool {
    let name = element.key;
    matches!(name, "input" | "select" | "textarea")
        || (!matches!(name, "keep-alive" | "slot" | "transition" | "transition-group") && is_custom)
}

fn collect_element_variables(element: &Element<'_>, source: &str) -> Vec<String> {
    let mut vars = Vec::new();
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let Some(val) = attr.value else {
            continue;
        };
        match dir.name.slice(source) {
            "for" => {
                if let Some((lhs, _)) = split_v_for_raw(val.span.slice(source)) {
                    extract_v_for_binding_names(lhs, &mut vars);
                }
            }
            "slot" | "#" | "slot-scope" => {
                extract_slot_binding_names(val.span.slice(source), &mut vars);
            }
            _ => {}
        }
    }
    vars
}
