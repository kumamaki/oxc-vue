//! `vue/v-if-else-key` — require `key` attribute for conditionally rendered repeated components.

use oxc_htmlish_parser::{
    Span,
    ast::{Element, NodeId, NodeKind, Root},
};
use rustc_hash::FxHashMap;

use crate::{
    Edit, Finding,
    casing::kebab_case,
    sfc::{
        SfcDocument, get_directive, has_bind_directive, has_plain_attr, has_v_pre,
        is_custom_component,
    },
};

pub const RULE_NAME: &str = "vue/v-if-else-key";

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

    let mut state = State {
        conditional_families: FxHashMap::default(),
        component_usage_stack: vec![FxHashMap::default()],
    };
    walk_children(root, template_id, doc.source, &mut state, out);
}

struct ConditionalFamily {
    if_node: NodeId,
    else_if_nodes: Vec<NodeId>,
    else_node: Option<NodeId>,
}

struct UsageInfo {
    count: usize,
    first_node: NodeId,
}

struct State<'a> {
    conditional_families: FxHashMap<NodeId, ConditionalFamily>,
    component_usage_stack: Vec<FxHashMap<&'a str, UsageInfo>>,
}

fn walk_children<'a>(
    root: &'a Root<'a>,
    parent: NodeId,
    source: &'a str,
    state: &mut State<'a>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        let raw_name = element.name.slice(source);
        if matches!(raw_name, "component" | "slot" | "template") {
            walk_children(root, id, source, state, out);
            continue;
        }

        let cond_kind = if get_directive(element, source, "if").is_some() {
            Some("if")
        } else if get_directive(element, source, "else-if").is_some() {
            Some("else-if")
        } else if get_directive(element, source, "else").is_some() {
            Some("else")
        } else {
            None
        };

        if let Some(kind) = cond_kind {
            match kind {
                "if" => {
                    state.conditional_families.insert(
                        parent,
                        ConditionalFamily {
                            if_node: id,
                            else_if_nodes: Vec::new(),
                            else_node: None,
                        },
                    );
                }
                "else-if" => {
                    state
                        .conditional_families
                        .entry(parent)
                        .or_insert_with(|| ConditionalFamily {
                            if_node: id,
                            else_if_nodes: Vec::new(),
                            else_node: None,
                        })
                        .else_if_nodes
                        .push(id);
                }
                "else" => {
                    state
                        .conditional_families
                        .entry(parent)
                        .or_insert_with(|| ConditionalFamily {
                            if_node: id,
                            else_if_nodes: Vec::new(),
                            else_node: None,
                        })
                        .else_node = Some(id);
                }
                _ => {}
            }
        }

        let is_custom = is_custom_component(element, source);
        let pushed_scope = if is_custom && cond_kind.is_none() {
            state.component_usage_stack.push(FxHashMap::default());
            true
        } else if is_custom {
            let (count_before, first_node) = {
                let current_scope =
                    state.component_usage_stack.last_mut().expect("usage stack is non-empty");
                let entry = current_scope
                    .entry(raw_name)
                    .or_insert(UsageInfo { count: 0, first_node: id });
                if entry.count == 0 {
                    entry.first_node = id;
                }
                let prev_count = entry.count;
                let first = entry.first_node;
                entry.count += 1;
                (prev_count, first)
            };

            if count_before > 0 {
                let unique_key = format!("{}-{}", kebab_case(raw_name), count_before + 1);
                check_for_key(root, id, parent, element, raw_name, &unique_key, state, source, out);
                if count_before == 1
                    && let NodeKind::Element(first_el) = &root[first_node].kind
                {
                    let first_key = format!("{}-1", kebab_case(raw_name));
                    check_for_key(
                        root, first_node, parent, first_el, raw_name, &first_key, state, source,
                        out,
                    );
                }
            }

            state.component_usage_stack.push(FxHashMap::default());
            true
        } else {
            false
        };

        walk_children(root, id, source, state, out);

        if pushed_scope {
            state.component_usage_stack.pop();
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "keeps key check helper direct without wrapper struct")]
fn check_for_key(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    element: &Element<'_>,
    component_name: &str,
    unique_key: &str,
    state: &State<'_>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    if !has_conditional_rendered_siblings(root, id, parent, component_name, source) {
        return;
    }
    let Some(family) = state.conditional_families.get(&parent) else {
        return;
    };
    if has_plain_attr(element, source, "key") || has_bind_directive(element, source, "key") {
        return;
    }
    let in_family =
        family.if_node == id || family.else_node == Some(id) || family.else_if_nodes.contains(&id);
    if !in_family {
        return;
    }

    let Span { start, end } = element.start_tag;
    let insert_pos = start + 1 + u32::try_from(component_name.len()).unwrap_or(0);
    out.push(Finding {
        rule: RULE_NAME,
        message: format!(
            "Conditionally rendered repeated component '{component_name}' expected to have a 'key' attribute."
        ),
        start,
        end,
        edits: vec![Edit {
            start: insert_pos,
            end: insert_pos,
            text: format!(" key=\"{unique_key}\""),
        }],
    });
}

fn has_conditional_rendered_siblings(
    root: &Root<'_>,
    id: NodeId,
    parent: NodeId,
    component_name: &str,
    source: &str,
) -> bool {
    root.children(parent).any(|(sibling_id, node)| {
        if sibling_id == id {
            return false;
        }
        let NodeKind::Element(el) = &node.kind else {
            return false;
        };
        el.name.slice(source) == component_name
            && (get_directive(el, source, "if").is_some()
                || get_directive(el, source, "else-if").is_some()
                || get_directive(el, source, "else").is_some())
    })
}
