//! Shared single-pass implementation for core `vue/valid-v-*` directive rules.

use oxc_allocator::Allocator;
use oxc_ast::ast::Expression;
use oxc_htmlish_parser::{
    Span,
    ast::{
        Attribute, AttributeKind, Element, Namespace, NodeId, NodeKind, Quote, Root, VueDirective,
    },
};
use oxc_span::GetSpan;

use crate::{
    Finding,
    expr::parse_expression,
    sfc::{SfcDocument, has_v_pre},
    tags::is_html_tag,
};

pub const RULE_VALID_V_CLOAK: &str = "vue/valid-v-cloak";
pub const RULE_VALID_V_ONCE: &str = "vue/valid-v-once";
pub const RULE_VALID_V_PRE: &str = "vue/valid-v-pre";
pub const RULE_VALID_V_HTML: &str = "vue/valid-v-html";
pub const RULE_VALID_V_TEXT: &str = "vue/valid-v-text";
pub const RULE_VALID_V_SHOW: &str = "vue/valid-v-show";
pub const RULE_VALID_V_IF: &str = "vue/valid-v-if";
pub const RULE_VALID_V_ELSE_IF: &str = "vue/valid-v-else-if";
pub const RULE_VALID_V_ELSE: &str = "vue/valid-v-else";
pub const RULE_VALID_V_IS: &str = "vue/valid-v-is";
pub const RULE_VALID_V_MEMO: &str = "vue/valid-v-memo";
pub const RULE_VALID_V_BIND: &str = "vue/valid-v-bind";

#[derive(Debug, Default, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "one enable bit per core valid-v-* rule")]
pub struct ValidDirectiveFlags {
    pub valid_v_cloak: bool,
    pub valid_v_once: bool,
    pub valid_v_pre: bool,
    pub valid_v_html: bool,
    pub valid_v_text: bool,
    pub valid_v_show: bool,
    pub valid_v_if: bool,
    pub valid_v_else_if: bool,
    pub valid_v_else: bool,
    pub valid_v_is: bool,
    pub valid_v_memo: bool,
    pub valid_v_bind: bool,
}

impl ValidDirectiveFlags {
    pub const fn any_enabled(self) -> bool {
        self.valid_v_cloak
            || self.valid_v_once
            || self.valid_v_pre
            || self.valid_v_html
            || self.valid_v_text
            || self.valid_v_show
            || self.valid_v_if
            || self.valid_v_else_if
            || self.valid_v_else
            || self.valid_v_is
            || self.valid_v_memo
            || self.valid_v_bind
    }
}

pub fn check(doc: &SfcDocument<'_>, flags: ValidDirectiveFlags, out: &mut Vec<Finding>) {
    if !flags.any_enabled() {
        return;
    }
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, flags, false, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    flags: ValidDirectiveFlags,
    in_v_for: bool,
    out: &mut Vec<Finding>,
) {
    let mut prev_element_has_if = false;

    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Element(element) => {
                // `valid-v-pre` must inspect the `v-pre` directive on this element before
                // skipping the element's compiled directives and descendants.
                // `oxc-htmlish-parser` parses `v-pre` (and `v-pre:...` / `v-pre....`) as a plain
                // attribute because it puts the element into raw mode, so handle both forms.
                if flags.valid_v_pre {
                    for attr in &element.attributes {
                        match &attr.kind {
                            AttributeKind::Vue(dir) if dir.name.slice(source) == "pre" => {
                                check_no_arg(RULE_VALID_V_PRE, "v-pre", dir, out);
                                check_no_modifiers(RULE_VALID_V_PRE, "v-pre", dir, out);
                                check_no_value(RULE_VALID_V_PRE, "v-pre", attr, out);
                            }
                            AttributeKind::Plain => {
                                check_plain_v_pre(attr, source, out);
                            }
                            _ => {}
                        }
                    }
                }

                if has_v_pre(element, source) {
                    prev_element_has_if = false;
                    continue;
                }

                let element_has_for = has_directive(element, source, "for");
                check_element_directives(
                    element,
                    source,
                    flags,
                    prev_element_has_if,
                    in_v_for,
                    out,
                );

                walk_children(root, id, source, flags, in_v_for || element_has_for, out);

                prev_element_has_if = has_directive(element, source, "if")
                    || has_directive(element, source, "else-if");
            }
            NodeKind::Text(text) => {
                if !text.content.is_empty() {
                    prev_element_has_if = false;
                }
            }
            NodeKind::Interpolation(_) | NodeKind::Cdata => {
                prev_element_has_if = false;
            }
            _ => {}
        }
    }
}

fn check_element_directives(
    element: &Element<'_>,
    source: &str,
    flags: ValidDirectiveFlags,
    prev_element_has_if: bool,
    in_v_for: bool,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let name = dir.name.slice(source);
        match name {
            "cloak" if flags.valid_v_cloak => {
                check_no_arg(RULE_VALID_V_CLOAK, "v-cloak", dir, out);
                check_no_modifiers(RULE_VALID_V_CLOAK, "v-cloak", dir, out);
                check_no_value(RULE_VALID_V_CLOAK, "v-cloak", attr, out);
            }
            "once" if flags.valid_v_once => {
                check_no_arg(RULE_VALID_V_ONCE, "v-once", dir, out);
                check_no_modifiers(RULE_VALID_V_ONCE, "v-once", dir, out);
                check_no_value(RULE_VALID_V_ONCE, "v-once", attr, out);
            }
            "html" if flags.valid_v_html => {
                check_no_arg(RULE_VALID_V_HTML, "v-html", dir, out);
                check_no_modifiers(RULE_VALID_V_HTML, "v-html", dir, out);
                check_requires_value(RULE_VALID_V_HTML, "v-html", attr, source, out);
            }
            "text" if flags.valid_v_text => {
                check_no_arg(RULE_VALID_V_TEXT, "v-text", dir, out);
                check_no_modifiers(RULE_VALID_V_TEXT, "v-text", dir, out);
                check_requires_value(RULE_VALID_V_TEXT, "v-text", attr, source, out);
            }
            "show" if flags.valid_v_show => {
                check_no_arg(RULE_VALID_V_SHOW, "v-show", dir, out);
                check_no_modifiers(RULE_VALID_V_SHOW, "v-show", dir, out);
                check_requires_value(RULE_VALID_V_SHOW, "v-show", attr, source, out);
                if element.key.eq_ignore_ascii_case("template") {
                    let span = attr.span();
                    out.push(Finding {
                        rule: RULE_VALID_V_SHOW,
                        message: "'v-show' directives cannot be put on <template> tags."
                            .to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
            }
            "if" if flags.valid_v_if => {
                let span = attr.span();
                if has_directive(element, source, "else") {
                    out.push(Finding {
                        rule: RULE_VALID_V_IF,
                        message: "'v-if' and 'v-else' directives can't exist on the same element. You may want 'v-else-if' directives.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                if has_directive(element, source, "else-if") {
                    out.push(Finding {
                        rule: RULE_VALID_V_IF,
                        message:
                            "'v-if' and 'v-else-if' directives can't exist on the same element."
                                .to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                check_no_arg(RULE_VALID_V_IF, "v-if", dir, out);
                check_no_modifiers(RULE_VALID_V_IF, "v-if", dir, out);
                check_requires_value(RULE_VALID_V_IF, "v-if", attr, source, out);
            }
            "else-if" if flags.valid_v_else_if => {
                let span = attr.span();
                if !prev_element_has_if {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE_IF,
                        message: "'v-else-if' directives require being preceded by the element which has a 'v-if' or 'v-else-if' directive.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                if has_directive(element, source, "if") {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE_IF,
                        message:
                            "'v-else-if' and 'v-if' directives can't exist on the same element."
                                .to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                if has_directive(element, source, "else") {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE_IF,
                        message:
                            "'v-else-if' and 'v-else' directives can't exist on the same element."
                                .to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                check_no_arg(RULE_VALID_V_ELSE_IF, "v-else-if", dir, out);
                check_no_modifiers(RULE_VALID_V_ELSE_IF, "v-else-if", dir, out);
                check_requires_value(RULE_VALID_V_ELSE_IF, "v-else-if", attr, source, out);
            }
            "else" if flags.valid_v_else => {
                let span = attr.span();
                if !prev_element_has_if {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE,
                        message: "'v-else' directives require being preceded by the element which has a 'v-if' or 'v-else-if' directive.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                if has_directive(element, source, "if") {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE,
                        message: "'v-else' and 'v-if' directives can't exist on the same element. You may want 'v-else-if' directives.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                if has_directive(element, source, "else-if") {
                    out.push(Finding {
                        rule: RULE_VALID_V_ELSE,
                        message:
                            "'v-else' and 'v-else-if' directives can't exist on the same element."
                                .to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
                check_no_arg(RULE_VALID_V_ELSE, "v-else", dir, out);
                check_no_modifiers(RULE_VALID_V_ELSE, "v-else", dir, out);
                check_no_value(RULE_VALID_V_ELSE, "v-else", attr, out);
            }
            "is" if flags.valid_v_is => {
                check_no_arg(RULE_VALID_V_IS, "v-is", dir, out);
                check_no_modifiers(RULE_VALID_V_IS, "v-is", dir, out);
                check_requires_value(RULE_VALID_V_IS, "v-is", attr, source, out);
                if element.namespace == Namespace::Html && !is_html_tag(element.key) {
                    let span = attr.span();
                    out.push(Finding {
                        rule: RULE_VALID_V_IS,
                        message: format!(
                            "'v-is' directive must be owned by a native HTML element, but '{}' is not.",
                            element.key
                        ),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
            }
            "memo" if flags.valid_v_memo => {
                if in_v_for {
                    out.push(Finding {
                        rule: RULE_VALID_V_MEMO,
                        message: "'v-memo' directive does not work inside 'v-for'.".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                }
                check_no_arg(RULE_VALID_V_MEMO, "v-memo", dir, out);
                check_no_modifiers(RULE_VALID_V_MEMO, "v-memo", dir, out);
                if !check_requires_value(RULE_VALID_V_MEMO, "v-memo", attr, source, out) {
                    continue;
                }
                if let Some(val) = attr.value {
                    check_v_memo_expression(val.span, source, out);
                }
            }
            "bind" | ":" | "." if flags.valid_v_bind => {
                for &modifier in &dir.modifiers {
                    let mod_name = modifier.slice(source);
                    if !matches!(mod_name, "prop" | "camel" | "sync" | "attr") {
                        out.push(Finding {
                            rule: RULE_VALID_V_BIND,
                            message: format!(
                                "'v-bind' directives don't support the modifier '{mod_name}'."
                            ),
                            start: modifier.start,
                            end: modifier.end,
                            edits: Vec::new(),
                        });
                    }
                }
                // Vue 3.4 same-name shorthand (`:id` or `.id` with a static argument and no `=`)
                // is only valid when there is a static argument and no `=` sign.
                let is_shorthand_without_value =
                    attr.value.is_none() && dir.argument.is_some_and(|arg| !arg.dynamic);
                if !is_shorthand_without_value {
                    check_requires_value(RULE_VALID_V_BIND, "v-bind", attr, source, out);
                }
            }
            _ => {}
        }
    }
}

fn check_v_memo_expression(val_span: Span, source: &str, out: &mut Vec<Finding>) {
    let raw = val_span.slice(source);
    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, trimmed) else {
        return;
    };
    let base = val_span.start + u32::try_from(leading_ws).unwrap_or(0);
    let mut stack = vec![&expr];
    while let Some(current) = stack.pop() {
        match current {
            Expression::ParenthesizedExpression(p) => stack.push(&p.expression),
            Expression::TSAsExpression(ts_as) => stack.push(&ts_as.expression),
            Expression::AssignmentExpression(assign) => stack.push(&assign.right),
            Expression::SequenceExpression(seq) => {
                if let Some(last) = seq.expressions.last() {
                    stack.push(last);
                }
            }
            Expression::ConditionalExpression(cond) => {
                stack.push(&cond.consequent);
                stack.push(&cond.alternate);
            }
            Expression::ObjectExpression(_)
            | Expression::ClassExpression(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::UnaryExpression(_)
            | Expression::BinaryExpression(_)
            | Expression::UpdateExpression(_) => {
                let s = current.span();
                out.push(Finding {
                    rule: RULE_VALID_V_MEMO,
                    message: "'v-memo' directives require the attribute value to be an array."
                        .to_string(),
                    start: base + s.start,
                    end: base + s.end,
                    edits: Vec::new(),
                });
            }
            _ => {}
        }
    }
}

pub fn has_directive(element: &Element<'_>, source: &str, name: &str) -> bool {
    element
        .attributes
        .iter()
        .any(|attr| matches!(&attr.kind, AttributeKind::Vue(dir) if dir.name.slice(source) == name))
}

fn check_plain_v_pre(attr: &Attribute<'_>, source: &str, out: &mut Vec<Finding>) {
    let raw_name = attr.name.slice(source);
    let Some(rest) = raw_name.strip_prefix("v-pre") else {
        return;
    };
    if !rest.is_empty() && !rest.starts_with(':') && !rest.starts_with('.') {
        return;
    }

    let base_offset = attr.name.start + u32::try_from("v-pre".len()).unwrap_or(0);
    let mut mod_tail = rest;
    let mut mod_offset = base_offset;

    if let Some(after_colon) = rest.strip_prefix(':') {
        let arg_len = after_colon.find('.').unwrap_or(after_colon.len());
        let arg_start = base_offset + 1;
        let arg_end = arg_start + u32::try_from(arg_len).unwrap_or(0);
        out.push(Finding {
            rule: RULE_VALID_V_PRE,
            message: "'v-pre' directives require no argument.".to_string(),
            start: arg_start,
            end: arg_end,
            edits: Vec::new(),
        });
        mod_tail = &after_colon[arg_len..];
        mod_offset = arg_end;
    }

    let mut cursor = mod_tail;
    let mut offset = mod_offset;
    while let Some(after_dot) = cursor.strip_prefix('.') {
        let m_len = after_dot.find('.').unwrap_or(after_dot.len());
        let m_start = offset + 1;
        let m_end = m_start + u32::try_from(m_len).unwrap_or(0);
        out.push(Finding {
            rule: RULE_VALID_V_PRE,
            message: "'v-pre' directives require no modifier.".to_string(),
            start: m_start,
            end: m_end,
            edits: Vec::new(),
        });
        cursor = &after_dot[m_len..];
        offset = m_end;
    }

    check_no_value(RULE_VALID_V_PRE, "v-pre", attr, out);
}

pub fn check_no_arg(
    rule: &'static str,
    dir_display: &str,
    dir: &VueDirective<'_>,
    out: &mut Vec<Finding>,
) {
    if let Some(arg) = dir.argument {
        out.push(Finding {
            rule,
            message: format!("'{dir_display}' directives require no argument."),
            start: arg.span.start,
            end: arg.span.end,
            edits: Vec::new(),
        });
    }
}

pub fn check_no_modifiers(
    rule: &'static str,
    dir_display: &str,
    dir: &VueDirective<'_>,
    out: &mut Vec<Finding>,
) {
    if let (Some(first), Some(last)) = (dir.modifiers.first(), dir.modifiers.last()) {
        out.push(Finding {
            rule,
            message: format!("'{dir_display}' directives require no modifier."),
            start: first.start,
            end: last.end,
            edits: Vec::new(),
        });
    }
}

pub fn check_no_value(
    rule: &'static str,
    dir_display: &str,
    attr: &Attribute<'_>,
    out: &mut Vec<Finding>,
) {
    if let Some(val) = attr.value {
        let quote_len = u32::from(val.quote != Quote::None);
        out.push(Finding {
            rule,
            message: format!("'{dir_display}' directives require no attribute value."),
            start: val.span.start.saturating_sub(quote_len),
            end: val.span.end + quote_len,
            edits: Vec::new(),
        });
    }
}

pub fn check_requires_value(
    rule: &'static str,
    dir_display: &str,
    attr: &Attribute<'_>,
    source: &str,
    out: &mut Vec<Finding>,
) -> bool {
    let is_missing_or_empty = attr.value.is_none_or(|val| val.span.slice(source).is_empty());
    if is_missing_or_empty {
        let span = attr.span();
        out.push(Finding {
            rule,
            message: format!("'{dir_display}' directives require an attribute value."),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
        return false;
    }
    true
}
