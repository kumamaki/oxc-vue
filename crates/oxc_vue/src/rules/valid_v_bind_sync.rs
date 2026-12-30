//! `vue/valid-v-bind-sync` — enforce valid `.sync` modifier on `v-bind` directives.

use oxc_allocator::Allocator;
use oxc_htmlish_parser::ast::{
    Attribute, AttributeKind, Element, NodeId, NodeKind, Root, VueDirective,
};
use rustc_hash::FxHashSet;

use crate::{
    Finding,
    expr::{
        extract_v_for_binding_names, is_assignable_lhs, is_maybe_null_object_member,
        is_optional_chain_member, parse_expression, split_v_for_raw, unwrapped_identifier_name,
    },
    sfc::{SfcDocument, has_v_pre},
    tags::is_platform_tag,
};

pub const RULE_NAME: &str = "vue/valid-v-bind-sync";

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
    let mut v_for_vars = FxHashSet::default();
    walk_children(root, template_id, doc.source, &mut v_for_vars, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    v_for_vars: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let added = collect_element_v_for_vars(element, source, v_for_vars);

        for attr in &element.attributes {
            let AttributeKind::Vue(dir) = &attr.kind else {
                continue;
            };
            if matches!(dir.name.slice(source), "bind" | ":" | ".")
                && dir.modifiers.iter().any(|modifier| modifier.slice(source) == "sync")
            {
                check_sync_directive(element, attr, dir, source, v_for_vars, out);
            }
        }

        walk_children(root, id, source, v_for_vars, out);

        for name in added {
            v_for_vars.remove(&name);
        }
    }
}

fn collect_element_v_for_vars(
    element: &Element<'_>,
    source: &str,
    v_for_vars: &mut FxHashSet<String>,
) -> Vec<String> {
    let mut added = Vec::new();
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        if dir.name.slice(source) != "for" {
            continue;
        }
        let mut extracted = Vec::new();
        if let Some(vfor) = &dir.for_expression {
            extract_v_for_binding_names(vfor.aliases.slice(source), &mut extracted);
        } else if let Some(val) = attr.value
            && let Some((lhs, _)) = split_v_for_raw(val.span.slice(source))
        {
            extract_v_for_binding_names(lhs, &mut extracted);
        }
        for name in extracted {
            if v_for_vars.insert(name.clone()) {
                added.push(name);
            }
        }
    }
    added
}

fn check_sync_directive(
    element: &Element<'_>,
    attr: &Attribute<'_>,
    _dir: &VueDirective<'_>,
    source: &str,
    v_for_vars: &FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    if !is_custom_component(element, source) {
        let span = attr.span();
        out.push(Finding {
            rule: RULE_NAME,
            message:
                "'.sync' modifier on 'v-bind' directive is not allowed on non-component elements."
                    .to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }

    let Some(val) = attr.value else {
        return;
    };
    let raw = val.span.slice(source).trim();
    if raw.is_empty() {
        return;
    }

    let allocator = Allocator::default();
    let Ok(expression) = parse_expression(&allocator, raw) else {
        return;
    };

    let message = if is_optional_chain_member(&expression) {
        Some("'.sync' modifier on 'v-bind' directive cannot be used with optional chaining.")
    } else if !is_assignable_lhs(&expression) {
        Some(
            "'.sync' modifier on 'v-bind' directive requires the attribute value which is valid as LHS.",
        )
    } else if is_maybe_null_object_member(&expression) {
        Some("'.sync' modifier on 'v-bind' directive cannot be used on a potentially null object.")
    } else if let Some(ident_name) = unwrapped_identifier_name(&expression)
        && v_for_vars.contains(ident_name)
    {
        Some("'.sync' modifier on 'v-bind' directive cannot update the iteration variable itself.")
    } else {
        None
    };

    if let Some(message) = message {
        out.push(Finding {
            rule: RULE_NAME,
            message: message.to_string(),
            start: val.span.start,
            end: val.span.end,
            edits: Vec::new(),
        });
    }
}

fn is_custom_component(element: &Element<'_>, source: &str) -> bool {
    if !is_platform_tag(element.key) {
        return true;
    }
    element.attributes.iter().any(|attr| match &attr.kind {
        AttributeKind::Plain => attr.name.slice(source) == "is",
        AttributeKind::Vue(dir) => {
            let name = dir.name.slice(source);
            name == "is"
                || (matches!(name, "bind" | ":")
                    && dir
                        .argument
                        .is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == "is"))
        }
        _ => false,
    })
}
