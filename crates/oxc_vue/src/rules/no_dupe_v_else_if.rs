//! `vue/no-dupe-v-else-if` — disallow duplicate conditions in `v-if` / `v-else-if` chains.

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, LogicalOperator};
use oxc_htmlish_parser::{
    Span,
    ast::{NodeId, NodeKind, Root},
};
use oxc_span::GetSpan;

use crate::{
    Finding,
    expr::{js_tokens_equal, parse_expression, unwrap_parens},
    sfc::{SfcDocument, get_directive, has_v_pre},
};

pub const RULE_NAME: &str = "vue/no-dupe-v-else-if";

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
    // Store parsed previous `v-if` / `v-else-if` conditions in the current chain.
    let mut chain_conditions: Vec<Option<ConditionText<'_>>> = Vec::new();

    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            chain_conditions.clear();
            continue;
        }

        if let Some(v_if) = get_directive(element, source, "if") {
            chain_conditions.clear();
            chain_conditions.push(extract_condition_text(v_if, source));
        } else if let Some(v_else_if) = get_directive(element, source, "else-if") {
            let current = extract_condition_text(v_else_if, source);
            if let Some(cond) = current {
                check_else_if_against_chain(cond, &chain_conditions, out);
            }
            chain_conditions.push(current);
        } else {
            chain_conditions.clear();
        }

        walk_children(root, id, source, out);
    }
}

#[derive(Clone, Copy)]
struct ConditionText<'a> {
    raw: &'a str,
    base_offset: u32,
}

fn extract_condition_text<'a>(
    attr: &oxc_htmlish_parser::ast::Attribute<'a>,
    source: &'a str,
) -> Option<ConditionText<'a>> {
    let val = attr.value?;
    let raw = val.span.slice(source);
    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(ConditionText {
        raw: trimmed,
        base_offset: val.span.start + u32::try_from(leading_ws).unwrap_or(0),
    })
}

fn check_else_if_against_chain(
    current: ConditionText<'_>,
    chain: &[Option<ConditionText<'_>>],
    out: &mut Vec<Finding>,
) {
    if chain.is_empty() {
        return;
    }

    let allocator = Allocator::default();
    let Ok(test_expr) = parse_expression(&allocator, current.raw) else {
        return;
    };

    // Build `listToCheck`: for top-level `a && b`, check `[a, b, a && b]`; otherwise `[test]`.
    let test_unwrapped = unwrap_parens(&test_expr);
    let mut targets: Vec<&Expression<'_>> = Vec::new();
    if matches!(
        test_unwrapped,
        Expression::LogicalExpression(log) if log.operator == LogicalOperator::And
    ) {
        split_by_logical(LogicalOperator::And, test_unwrapped, &mut targets);
        targets.push(test_unwrapped);
    } else {
        targets.push(test_unwrapped);
    }

    let mut list_to_check: Vec<OrOperands<'_>> =
        targets.into_iter().map(|expr| build_or_operands(expr, current.raw, current.base_offset)).collect();

    // Parse each prior condition in reverse order (mirroring ESLint's backward sibling walk).
    for prev_opt in chain.iter().rev() {
        let Some(prev) = prev_opt else {
            continue;
        };
        let prev_alloc = Allocator::default();
        let Ok(prev_expr) = parse_expression(&prev_alloc, prev.raw) else {
            continue;
        };
        let prev_or = build_or_operands(unwrap_parens(&prev_expr), prev.raw, prev.base_offset);

        for condition in &mut list_to_check {
            condition.branches.retain(|branch| {
                prev_or.branches.iter().all(|prev_branch| !is_subset(prev_branch, branch))
            });
            if condition.branches.is_empty() {
                out.push(Finding {
                    rule: RULE_NAME,
                    message: "This branch can never execute. Its condition is a duplicate or covered by previous conditions in the `v-if` / `v-else-if` chain.".to_string(),
                    start: condition.span.start,
                    end: condition.span.end,
                    edits: Vec::new(),
                });
                return;
            }
        }
    }
}

struct OrOperands<'a> {
    span: Span,
    branches: Vec<Vec<CondNode<'a>>>,
}

/// Owned/borrowed representation of a condition expression for commutative `&&`/`||` comparison.
enum CondNode<'a> {
    Logical { op: LogicalOperator, left: Box<Self>, right: Box<Self>, raw: &'a str },
    Leaf { kind: u8, raw: &'a str },
}

fn build_or_operands<'a>(
    expr: &Expression<'_>,
    source: &'a str,
    base_offset: u32,
) -> OrOperands<'a> {
    let s = expr.span();
    let span = Span::new(base_offset + s.start, base_offset + s.end);
    let mut or_parts = Vec::new();
    split_by_logical(LogicalOperator::Or, expr, &mut or_parts);

    let branches = or_parts
        .into_iter()
        .map(|or_part| {
            let mut and_parts = Vec::new();
            split_by_logical(LogicalOperator::And, or_part, &mut and_parts);
            and_parts.into_iter().map(|leaf| to_cond_node(leaf, source)).collect()
        })
        .collect();

    OrOperands { span, branches }
}

fn split_by_logical<'a>(
    op: LogicalOperator,
    expr: &'a Expression<'a>,
    out: &mut Vec<&'a Expression<'a>>,
) {
    let unwrapped = unwrap_parens(expr);
    if let Expression::LogicalExpression(log) = unwrapped
        && log.operator == op
    {
        split_by_logical(op, &log.left, out);
        split_by_logical(op, &log.right, out);
        return;
    }
    out.push(unwrapped);
}

fn to_cond_node<'a>(expr: &Expression<'_>, source: &'a str) -> CondNode<'a> {
    let unwrapped = unwrap_parens(expr);
    let s = unwrapped.span();
    let raw = &source[s.start as usize..s.end as usize];
    if let Expression::LogicalExpression(log) = unwrapped
        && matches!(log.operator, LogicalOperator::And | LogicalOperator::Or)
    {
        return CondNode::Logical {
            op: log.operator,
            left: Box::new(to_cond_node(&log.left, source)),
            right: Box::new(to_cond_node(&log.right, source)),
            raw,
        };
    }
    CondNode::Leaf { kind: expr_discriminant(unwrapped), raw }
}

fn is_subset(a: &[CondNode<'_>], b: &[CondNode<'_>]) -> bool {
    a.iter().all(|item_a| b.iter().any(|item_b| cond_nodes_equal(item_a, item_b)))
}

fn cond_nodes_equal(a: &CondNode<'_>, b: &CondNode<'_>) -> bool {
    match (a, b) {
        (
            CondNode::Logical { op: op_a, left: la, right: ra, raw: raw_a },
            CondNode::Logical { op: op_b, left: lb, right: rb, raw: raw_b },
        ) => {
            if js_tokens_equal(raw_a, raw_b) {
                return true;
            }
            op_a == op_b
                && ((cond_nodes_equal(la, lb) && cond_nodes_equal(ra, rb))
                    || (cond_nodes_equal(la, rb) && cond_nodes_equal(ra, lb)))
        }
        (CondNode::Leaf { kind: ka, raw: ra }, CondNode::Leaf { kind: kb, raw: rb }) => {
            ka == kb && js_tokens_equal(ra, rb)
        }
        _ => false,
    }
}

fn expr_discriminant(expr: &Expression<'_>) -> u8 {
    match expr {
        Expression::Identifier(_) => 1,
        Expression::BinaryExpression(_) => 2,
        Expression::UnaryExpression(_) => 3,
        Expression::CallExpression(_) => 4,
        Expression::StaticMemberExpression(_)
        | Expression::ComputedMemberExpression(_)
        | Expression::PrivateFieldExpression(_) => 5,
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_) => 6,
        Expression::LogicalExpression(_) => 7,
        Expression::ConditionalExpression(_) => 8,
        Expression::ChainExpression(_) => 9,
        Expression::ArrayExpression(_) => 10,
        Expression::ObjectExpression(_) => 11,
        Expression::TemplateLiteral(_) => 12,
        _ => 255,
    }
}
