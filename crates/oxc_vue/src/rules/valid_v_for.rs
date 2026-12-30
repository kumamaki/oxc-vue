//! `vue/valid-v-for` — enforce valid `v-for` directives.

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, IdentifierReference, Statement};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Root, VueDirective},
};
use oxc_parser::Source;
use oxc_span::SourceType;
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Finding,
    expr::{extract_v_for_binding_names, find_v_for_delimiter, split_v_for_raw},
    rules::valid_directives::{check_no_arg, check_no_modifiers, check_requires_value},
    sfc::{SfcDocument, has_v_pre, is_custom_component},
};

pub const RULE_NAME: &str = "vue/valid-v-for";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct ValidVForOptions {
    pub allow_empty_alias: bool,
}

impl ValidVForOptions {
    /// Parse ESLint options `[{ allowEmptyAlias?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
    }
}

pub fn check(doc: &SfcDocument<'_>, options: ValidVForOptions, out: &mut Vec<Finding>) {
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
    options: ValidVForOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        for attr in &element.attributes {
            if let AttributeKind::Vue(dir) = &attr.kind
                && dir.name.slice(source) == "for"
            {
                check_v_for(root, id, element, attr, dir, source, options, out);
            }
        }
        walk_children(root, id, source, options, out);
    }
}

#[expect(clippy::too_many_arguments, reason = "directive check context")]
fn check_v_for(
    root: &Root<'_>,
    element_id: NodeId,
    element: &Element<'_>,
    attr: &Attribute<'_>,
    dir: &VueDirective<'_>,
    source: &str,
    options: ValidVForOptions,
    out: &mut Vec<Finding>,
) {
    let mut v_for_vars = FxHashSet::default();
    if let Some(val) = attr.value {
        let mut names = Vec::new();
        if let Some(vfor) = &dir.for_expression {
            extract_v_for_binding_names(vfor.aliases.slice(source), &mut names);
        } else if let Some((lhs, _)) = split_v_for_raw(val.span.slice(source)) {
            extract_v_for_binding_names(lhs, &mut names);
        }
        v_for_vars.extend(names);
    }

    check_key(root, element_id, element, &v_for_vars, source, out);
    check_no_arg(RULE_NAME, "v-for", dir, out);
    check_no_modifiers(RULE_NAME, "v-for", dir, out);
    if !check_requires_value(RULE_NAME, "v-for", attr, source, out) {
        return;
    }

    let Some(val) = attr.value else {
        return;
    };
    let raw = val.span.slice(source);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed_end = raw.trim_end().len();
    let expr_span = Span::new(
        val.span.start + u32::try_from(leading_ws).unwrap_or(0),
        val.span.start + u32::try_from(trimmed_end).unwrap_or(0),
    );

    let Some((delim_start, delim_end, _)) = find_v_for_delimiter(raw) else {
        // No `in`/`of` delimiter: if it parses as a JS expression (like `v-for="items"`),
        // report `unexpectedExpression`; syntax errors are left to `vue/no-parsing-error`.
        if is_valid_js_expr(trimmed) {
            let quote_len = u32::from(val.quote != oxc_htmlish_parser::ast::Quote::None);
            out.push(Finding {
                rule: RULE_NAME,
                message: "'v-for' directives require the special syntax '<alias> in <expression>'."
                    .to_string(),
                start: val.span.start.saturating_sub(quote_len),
                end: val.span.end + quote_len,
                edits: Vec::new(),
            });
        }
        return;
    };

    let lhs_raw = &raw[..delim_start];
    let rhs_raw = &raw[delim_end..];
    if lhs_raw.trim().is_empty() || rhs_raw.trim().is_empty() {
        return;
    }

    check_lhs_aliases(lhs_raw, val.span.start, expr_span, options, out);
}

fn check_lhs_aliases(
    lhs_raw: &str,
    val_start: u32,
    expr_span: Span,
    options: ValidVForOptions,
    out: &mut Vec<Finding>,
) {
    let trimmed = lhs_raw.trim();
    let trimmed_rel = lhs_raw.len() - lhs_raw.trim_start().len();
    let (inner, inner_base) =
        if let Some(stripped) = trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            (stripped, val_start + u32::try_from(trimmed_rel + 1).unwrap_or(0))
        } else {
            (trimmed, val_start + u32::try_from(trimmed_rel).unwrap_or(0))
        };

    // Split top-level comma-separated slots so empty slots like `(, i)` or `(x, , idx)` are preserved.
    let slots = split_top_level_commas(inner);
    if slots.is_empty() {
        return;
    }

    // Slot 0: value alias (can be Identifier or destructuring pattern; empty only if `allowEmptyAlias`).
    let (s0_start, s0_end) = slots[0];
    let s0 = inner[s0_start..s0_end].trim();
    if s0.is_empty() {
        if !options.allow_empty_alias {
            out.push(Finding {
                rule: RULE_NAME,
                message: "Invalid empty alias.".to_string(),
                start: expr_span.start,
                end: expr_span.end,
                edits: Vec::new(),
            });
        }
    } else if !is_valid_binding_pattern(s0) {
        return;
    }

    // Slot 1 (key) and Slot 2 (index): must be a simple Identifier (or empty if `allowEmptyAlias`).
    for &(slot_start, slot_end) in slots.iter().skip(1).take(2) {
        let piece = &inner[slot_start..slot_end];
        let piece_trimmed = piece.trim();
        if piece_trimmed.is_empty() {
            if !options.allow_empty_alias {
                out.push(Finding {
                    rule: RULE_NAME,
                    message: "Invalid empty alias.".to_string(),
                    start: expr_span.start,
                    end: expr_span.end,
                    edits: Vec::new(),
                });
            }
            continue;
        }
        if !is_simple_binding_identifier(piece_trimmed) {
            // Only report if the slot is at least a parseable pattern/expression (matches vue-eslint-parser).
            if is_valid_binding_pattern(piece_trimmed) {
                let ws = piece.len() - piece.trim_start().len();
                let start = inner_base + u32::try_from(slot_start + ws).unwrap_or(0);
                let end = start + u32::try_from(piece_trimmed.len()).unwrap_or(0);
                out.push(Finding {
                    rule: RULE_NAME,
                    message: format!("Invalid alias '{piece_trimmed}'."),
                    start,
                    end,
                    edits: Vec::new(),
                });
            }
        }
    }
}

fn check_key(
    root: &Root<'_>,
    element_id: NodeId,
    element: &Element<'_>,
    v_for_vars: &FxHashSet<String>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let v_bind_key = find_v_bind_key(element, source);
    if v_bind_key.is_none() && element.key.eq_ignore_ascii_case("template") {
        for (child_id, child_node) in root.children(element_id) {
            if let NodeKind::Element(child_el) = &child_node.kind {
                check_child_key(root, child_id, child_el, v_for_vars, source, out);
            }
        }
        return;
    }
    if v_bind_key.is_none() && is_custom_component(element, source) {
        out.push(Finding {
            rule: RULE_NAME,
            message: "Custom elements in iteration require 'v-bind:key' directives.".to_string(),
            start: element.start_tag.start,
            end: element.start_tag.end,
            edits: Vec::new(),
        });
    }
    if let Some(key_attr) = v_bind_key
        && !v_for_vars.is_empty()
        && !key_uses_v_for_var(key_attr, v_for_vars, source)
    {
        let span = key_attr.span();
        out.push(Finding {
            rule: RULE_NAME,
            message:
                "Expected 'v-bind:key' directive to use the variables which are defined by the 'v-for' directive."
                    .to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }
}

fn check_child_key(
    root: &Root<'_>,
    child_id: NodeId,
    child_el: &Element<'_>,
    parent_v_for_vars: &FxHashSet<String>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    // If the child has its own `v-for` whose RHS references a parent `v-for` var, skip checking
    // the parent's key on this child (matches `eslint-plugin-vue`'s `checkChildKey`).
    for attr in &child_el.attributes {
        if let AttributeKind::Vue(dir) = &attr.kind
            && dir.name.slice(source) == "for"
        {
            let rhs = dir.for_expression.as_ref().map(|vf| vf.source.slice(source)).or_else(|| {
                attr.value.and_then(|v| split_v_for_raw(v.span.slice(source)).map(|(_, r)| r))
            });
            if let Some(rhs) = rhs
                && expression_references_any(rhs, parent_v_for_vars)
            {
                return;
            }
        }
    }
    check_key(root, child_id, child_el, parent_v_for_vars, source, out);
}

fn find_v_bind_key<'a>(element: &'a Element<'a>, source: &str) -> Option<&'a Attribute<'a>> {
    element.attributes.iter().find(|attr| {
        matches!(
            &attr.kind,
            AttributeKind::Vue(dir)
                if matches!(dir.name.slice(source), "bind" | ":")
                    && dir.argument.is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == "key")
        )
    })
}

fn key_uses_v_for_var(
    key_attr: &Attribute<'_>,
    v_for_vars: &FxHashSet<String>,
    source: &str,
) -> bool {
    let Some(val) = key_attr.value else {
        // Vue 3.4 `:key` same-name shorthand references `key`.
        return v_for_vars.contains("key");
    };
    expression_references_any(val.span.slice(source), v_for_vars)
}

fn expression_references_any(expr_source: &str, vars: &FxHashSet<String>) -> bool {
    let trimmed = expr_source.trim();
    if trimmed.is_empty() {
        return false;
    }
    let allocator = Allocator::default();
    let wrapped = format!("({trimmed}\n);");
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return false;
    }
    let mut finder = RefFinder { vars, found: false };
    finder.visit_program(&parsed.program);
    finder.found
}

struct RefFinder<'a> {
    vars: &'a FxHashSet<String>,
    found: bool,
}

impl<'a> Visit<'a> for RefFinder<'_> {
    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        if self.vars.contains(ident.name.as_str()) {
            self.found = true;
        }
    }

    fn visit_static_member_expression(&mut self, expr: &oxc_ast::ast::StaticMemberExpression<'a>) {
        // Visit only `.object`, not `.property` (which is an IdentifierName, not a reference).
        self.visit_expression(&expr.object);
    }

    fn visit_object_property(&mut self, prop: &oxc_ast::ast::ObjectProperty<'a>) {
        if prop.key.is_expression() {
            self.visit_property_key(&prop.key);
        }
        self.visit_expression(&prop.value);
    }

    fn visit_program(&mut self, program: &oxc_ast::ast::Program<'a>) {
        walk::walk_program(self, program);
    }
}

fn is_valid_js_expr(trimmed: &str) -> bool {
    let allocator = Allocator::default();
    let wrapped = format!("({trimmed}\n);");
    Source::from_str(&wrapped, SourceType::ts(), &allocator).parse().diagnostics.is_empty()
}

fn is_valid_binding_pattern(slot: &str) -> bool {
    let allocator = Allocator::default();
    let wrapped = format!("function _({slot}) {{}}");
    Source::from_str(&wrapped, SourceType::ts(), &allocator).parse().diagnostics.is_empty()
}

fn is_simple_binding_identifier(slot: &str) -> bool {
    let allocator = Allocator::default();
    let wrapped = format!("function _({slot}) {{}}");
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return false;
    }
    if let Some(Statement::FunctionDeclaration(func)) = parsed.program.body.first()
        && func.params.items.len() == 1
        && func.params.rest.is_none()
    {
        return matches!(func.params.items[0].pattern, BindingPattern::BindingIdentifier(_));
    }
    false
}

fn split_top_level_commas(s: &str) -> Vec<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push((start, i));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push((start, bytes.len()));
    out
}
