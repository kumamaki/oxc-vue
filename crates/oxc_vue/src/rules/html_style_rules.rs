//! HTML & template style / simplification rules:
//! - `vue/html-button-has-type`
//! - `vue/html-end-tags`
//! - `vue/html-quotes`
//! - `vue/html-self-closing`
//! - `vue/no-negated-v-if-condition`
//! - `vue/no-useless-mustaches`
//! - `vue/no-useless-template-attributes`
//! - `vue/no-useless-v-bind`
//! - `vue/no-literals-in-template`
//! - `vue/no-multi-spaces`
//! - `vue/mustache-interpolation-spacing`

use cow_utils::CowUtils;
use oxc_allocator::Allocator;
use oxc_ast::ast::{BinaryOperator, Expression, UnaryOperator};
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, Interpolation, Namespace, NodeId, NodeKind, Quote, Root},
};
use oxc_span::GetSpan;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    expr::{
        collect_referenced_identifiers, extract_slot_binding_names, extract_v_for_binding_names,
        is_empty_js, parse_expression, split_v_for_raw, unwrap_parens,
    },
    regex_match::PatternMatcher,
    sfc::{
        SfcDocument, canonical_directive_name, get_bind_directive, get_directive, get_plain_attr,
        has_v_pre, is_custom_component,
    },
    tags::is_void_tag,
};

pub const RULE_HTML_BUTTON_HAS_TYPE: &str = "vue/html-button-has-type";
pub const RULE_HTML_END_TAGS: &str = "vue/html-end-tags";
pub const RULE_HTML_QUOTES: &str = "vue/html-quotes";
pub const RULE_HTML_SELF_CLOSING: &str = "vue/html-self-closing";
pub const RULE_NO_NEGATED_V_IF_CONDITION: &str = "vue/no-negated-v-if-condition";
pub const RULE_NO_USELESS_MUSTACHES: &str = "vue/no-useless-mustaches";
pub const RULE_NO_USELESS_TEMPLATE_ATTRIBUTES: &str = "vue/no-useless-template-attributes";
pub const RULE_NO_USELESS_V_BIND: &str = "vue/no-useless-v-bind";
pub const RULE_NO_LITERALS_IN_TEMPLATE: &str = "vue/no-literals-in-template";
pub const RULE_NO_MULTI_SPACES: &str = "vue/no-multi-spaces";
pub const RULE_MUSTACHE_INTERPOLATION_SPACING: &str = "vue/mustache-interpolation-spacing";

// ---------------------------------------------------------------------------
// Options structs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HtmlButtonHasTypeOptions {
    pub button: bool,
    pub submit: bool,
    pub reset: bool,
}

impl Default for HtmlButtonHasTypeOptions {
    fn default() -> Self {
        Self { button: true, submit: true, reset: true }
    }
}

impl HtmlButtonHasTypeOptions {
    /// Parse ESLint options `[{ button?: boolean, submit?: boolean, reset?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuoteStyle {
    #[default]
    Double,
    Single,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawHtmlQuotesSecond {
    avoid_escape: bool,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HtmlQuotesOptions {
    pub style: QuoteStyle,
    pub avoid_escape: bool,
}

impl HtmlQuotesOptions {
    /// Parse ESLint options `["double" | "single", { avoidEscape?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => {
                let style: QuoteStyle =
                    serde_json::from_value(first.clone()).map_err(|error| error.to_string())?;
                Ok(Self { style, avoid_escape: false })
            }
            [first, second] => {
                let style: QuoteStyle =
                    serde_json::from_value(first.clone()).map_err(|error| error.to_string())?;
                let rest: RawHtmlQuotesSecond =
                    serde_json::from_value(second.clone()).map_err(|error| error.to_string())?;
                Ok(Self { style, avoid_escape: rest.avoid_escape })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelfClosingMode {
    #[default]
    Always,
    Never,
    Any,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HtmlSelfClosingHtmlOptions {
    #[serde(rename = "void")]
    pub void_elements: SelfClosingMode,
    pub normal: SelfClosingMode,
    pub component: SelfClosingMode,
}

impl Default for HtmlSelfClosingHtmlOptions {
    fn default() -> Self {
        Self {
            void_elements: SelfClosingMode::Never,
            normal: SelfClosingMode::Always,
            component: SelfClosingMode::Always,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HtmlSelfClosingOptions {
    pub html: HtmlSelfClosingHtmlOptions,
    pub svg: SelfClosingMode,
    pub math: SelfClosingMode,
}

impl Default for HtmlSelfClosingOptions {
    fn default() -> Self {
        Self {
            html: HtmlSelfClosingHtmlOptions::default(),
            svg: SelfClosingMode::Always,
            math: SelfClosingMode::Always,
        }
    }
}

impl HtmlSelfClosingOptions {
    /// Parse ESLint options `[{ html?: { void?, normal?, component? }, svg?, math? }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UselessStringOptions {
    pub ignore_includes_comment: bool,
    pub ignore_string_escape: bool,
}

impl UselessStringOptions {
    /// Parse ESLint options `[{ ignoreIncludesComment?: boolean, ignoreStringEscape?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawNoLiteralsOptions {
    ignores: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoLiteralsInTemplateOptions {
    pub ignores: PatternMatcher,
}

impl NoLiteralsInTemplateOptions {
    /// Parse ESLint options `[{ ignores?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let parsed: RawNoLiteralsOptions = parse_single_object(raw)?;
        Ok(Self { ignores: PatternMatcher::compile(&parsed.ignores)? })
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoMultiSpacesOptions {
    #[serde(rename = "ignoreProperties")]
    pub ignore_properties: bool,
    #[serde(rename = "ignoreEOLComments")]
    pub ignore_eol_comments: bool,
}

impl NoMultiSpacesOptions {
    /// Parse ESLint options `[{ ignoreProperties?: boolean, ignoreEOLComments?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MustacheSpacingStyle {
    #[default]
    Always,
    Never,
}

impl MustacheSpacingStyle {
    /// Parse ESLint options `["always" | "never"]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
    }
}

// ---------------------------------------------------------------------------
// Config & Entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct HtmlStyleConfig {
    pub html_button_has_type: Option<HtmlButtonHasTypeOptions>,
    pub html_end_tags: bool,
    pub html_quotes: Option<HtmlQuotesOptions>,
    pub html_self_closing: Option<HtmlSelfClosingOptions>,
    pub no_negated_v_if_condition: bool,
    pub no_useless_mustaches: Option<UselessStringOptions>,
    pub no_useless_template_attributes: bool,
    pub no_useless_v_bind: Option<UselessStringOptions>,
    pub no_literals_in_template: Option<NoLiteralsInTemplateOptions>,
    pub no_multi_spaces: Option<NoMultiSpacesOptions>,
    pub mustache_interpolation_spacing: Option<MustacheSpacingStyle>,
}

impl HtmlStyleConfig {
    pub const fn any_enabled(&self) -> bool {
        self.html_button_has_type.is_some()
            || self.html_end_tags
            || self.html_quotes.is_some()
            || self.html_self_closing.is_some()
            || self.no_negated_v_if_condition
            || self.no_useless_mustaches.is_some()
            || self.no_useless_template_attributes
            || self.no_useless_v_bind.is_some()
            || self.no_literals_in_template.is_some()
            || self.no_multi_spaces.is_some()
            || self.mustache_interpolation_spacing.is_some()
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &HtmlStyleConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
        return;
    }
    let Some(root) = &doc.root else {
        return;
    };
    let source = doc.source;

    if let Some(opts) = config.no_multi_spaces {
        check_no_multi_spaces(root, source, opts, out);
    }

    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };

    let mut upper_vars: Vec<Vec<String>> = Vec::new();
    walk_children(
        root,
        template_id,
        source,
        doc.has_invalid_eof,
        doc.recovery_cut_offset,
        config,
        &mut upper_vars,
        out,
    );
}

#[expect(clippy::too_many_arguments, reason = "recursive template walker passes SFC metadata directly")]
fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    has_invalid_eof: bool,
    recovery_cut_offset: Option<u32>,
    config: &HtmlStyleConfig,
    upper_vars: &mut Vec<Vec<String>>,
    out: &mut Vec<Finding>,
) {
    let children: Vec<(NodeId, &oxc_htmlish_parser::ast::Node<'_>)> =
        root.children(parent).collect();

    for (idx, &(id, node)) in children.iter().enumerate() {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                if let Some(opts) = config.no_useless_mustaches {
                    check_no_useless_mustaches(node.span, source, opts, out);
                }
                if let Some(style) = config.mustache_interpolation_spacing {
                    check_mustache_spacing(node.span, source, style, out);
                }
            }
            NodeKind::Element(element) => {
                if let Some(opts) = config.html_quotes
                    && !has_invalid_eof
                {
                    check_html_quotes(element, source, opts, out);
                }
                if config.html_end_tags && !has_invalid_eof {
                    check_html_end_tags(element, node.span, recovery_cut_offset, source, out);
                }
                if let Some(opts) = config.html_self_closing
                    && !has_invalid_eof
                {
                    check_html_self_closing(element, node.span, source, opts, out);
                }

                if has_v_pre(element, source) {
                    continue;
                }

                let own_vars = collect_element_vars(element, source);
                let pushed = !own_vars.is_empty();
                if pushed {
                    upper_vars.push(own_vars);
                }

                if let Some(opts) = config.html_button_has_type
                    && element.name.slice(source) == "button"
                {
                    check_html_button_has_type(element, source, opts, out);
                }

                if config.no_negated_v_if_condition {
                    check_no_negated_v_if_condition(element, node.span, &children[idx + 1..], source, out);
                }

                if config.no_useless_template_attributes && element.key == "template" {
                    check_no_useless_template_attributes(element, source, out);
                }

                if let Some(opts) = config.no_useless_v_bind {
                    check_no_useless_v_bind(element, source, opts, out);
                }

                if let Some(opts) = &config.no_literals_in_template {
                    check_no_literals_in_template(element, source, opts, upper_vars, out);
                }

                walk_children(
                    root,
                    id,
                    source,
                    has_invalid_eof,
                    recovery_cut_offset,
                    config,
                    upper_vars,
                    out,
                );

                if pushed {
                    upper_vars.pop();
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/html-button-has-type`
// ---------------------------------------------------------------------------

fn check_html_button_has_type(
    element: &Element<'_>,
    source: &str,
    options: HtmlButtonHasTypeOptions,
    out: &mut Vec<Finding>,
) {
    if let Some(type_attr) = get_plain_attr(element, source, "type") {
        let Some(val) = type_attr.value else {
            let span = type_attr.span();
            out.push(Finding {
                rule: RULE_HTML_BUTTON_HAS_TYPE,
                message: "A value must be set for button type attribute.".to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            return;
        };
        let str_val = val.span.slice(source);
        let val_span = quoted_value_span(val);
        if str_val.is_empty() {
            out.push(Finding {
                rule: RULE_HTML_BUTTON_HAS_TYPE,
                message: "A value must be set for button type attribute.".to_string(),
                start: val_span.start,
                end: val_span.end,
                edits: Vec::new(),
            });
            return;
        }
        let lower = str_val.cow_to_ascii_lowercase();
        let allowed = match lower.as_ref() {
            "button" => Some(options.button),
            "submit" => Some(options.submit),
            "reset" => Some(options.reset),
            _ => None,
        };
        match allowed {
            None => out.push(Finding {
                rule: RULE_HTML_BUTTON_HAS_TYPE,
                message: format!("{str_val} is an invalid value for button type attribute."),
                start: val_span.start,
                end: val_span.end,
                edits: Vec::new(),
            }),
            Some(false) => out.push(Finding {
                rule: RULE_HTML_BUTTON_HAS_TYPE,
                message: format!("{str_val} is a forbidden value for button type attribute."),
                start: val_span.start,
                end: val_span.end,
                edits: Vec::new(),
            }),
            Some(true) => {}
        }
        return;
    }

    if let Some(type_dir) = get_bind_directive(element, source, "type") {
        let missing_expr = match type_dir.value {
            None => true,
            Some(val) => {
                let raw = val.span.slice(source);
                if is_empty_js(raw) {
                    true
                } else {
                    let allocator = Allocator::default();
                    parse_expression(&allocator, raw).is_err()
                }
            }
        };
        if missing_expr {
            let span = type_dir.value.map_or_else(|| type_dir.span(), quoted_value_span);
            out.push(Finding {
                rule: RULE_HTML_BUTTON_HAS_TYPE,
                message: "A value must be set for button type attribute.".to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
        return;
    }

    out.push(Finding {
        rule: RULE_HTML_BUTTON_HAS_TYPE,
        message: "Missing an explicit type attribute for button.".to_string(),
        start: element.start_tag.start,
        end: element.start_tag.end,
        edits: Vec::new(),
    });
}

// ---------------------------------------------------------------------------
// `vue/html-end-tags`
// ---------------------------------------------------------------------------

fn check_html_end_tags(
    element: &Element<'_>,
    node_span: Span,
    recovery_cut_offset: Option<u32>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let name = element.key;
    if !is_void_tag(name) && element.end_tag.is_none() && !element.self_closing {
        // When prefix recovery stopped right at `</name>`, this outer element actually has a
        // closing tag in the source — only its unclosed inner child is missing one.
        if let Some(cut) = recovery_cut_offset
            && let Some(tail) = source.get(cut as usize..)
            && let Some(after_slash) = tail.strip_prefix("</")
            && let Some(close_name) = after_slash.split(|c: char| c.is_ascii_whitespace() || c == '>').next()
            && close_name.eq_ignore_ascii_case(name)
        {
            return;
        }
        out.push(Finding {
            rule: RULE_HTML_END_TAGS,
            message: format!("'<{name}>' should have an end tag."),
            start: element.start_tag.start,
            end: element.start_tag.end,
            edits: vec![Edit {
                start: node_span.end,
                end: node_span.end,
                text: format!("</{name}>"),
            }],
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/html-quotes`
// ---------------------------------------------------------------------------

fn check_html_quotes(
    element: &Element<'_>,
    source: &str,
    options: HtmlQuotesOptions,
    out: &mut Vec<Finding>,
) {
    let (quote_char, quote_name) = match options.style {
        QuoteStyle::Double => ('"', "double quotes"),
        QuoteStyle::Single => ('\'', "single quotes"),
    };

    for attr in &element.attributes {
        let Some(val) = attr.value else {
            continue;
        };
        let val_span = quoted_value_span(val);
        let text = val_span.slice(source);
        let Some(first_char) = text.chars().next() else {
            continue;
        };
        if first_char == quote_char {
            continue;
        }
        let is_quoted = matches!(first_char, '"' | '\'');
        let content_text = val.span.slice(source);
        if options.avoid_escape && is_quoted && content_text.contains(quote_char) {
            continue;
        }

        let mut use_double = options.style == QuoteStyle::Double;
        if options.avoid_escape && !is_quoted && content_text.contains(quote_char) {
            use_double = if options.style == QuoteStyle::Double {
                content_text.contains('\'')
            } else {
                !content_text.contains('"')
            };
        }
        let replacement = if use_double {
            format!("\"{}\"", content_text.cow_replace('"', "&quot;"))
        } else {
            format!("'{}'", content_text.cow_replace('\'', "&apos;"))
        };

        out.push(Finding {
            rule: RULE_HTML_QUOTES,
            message: format!("Expected to be enclosed by {quote_name}."),
            start: val_span.start,
            end: val_span.end,
            edits: vec![Edit { start: val_span.start, end: val_span.end, text: replacement }],
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/html-self-closing`
// ---------------------------------------------------------------------------

fn check_html_self_closing(
    element: &Element<'_>,
    node_span: Span,
    source: &str,
    options: HtmlSelfClosingOptions,
    out: &mut Vec<Finding>,
) {
    let raw_name = element.name.slice(source);
    let is_vue_builtin_el = matches!(
        element.key,
        "template" | "slot" | "component"
    ) || raw_name.eq_ignore_ascii_case("template")
        || raw_name.eq_ignore_ascii_case("slot")
        || raw_name.eq_ignore_ascii_case("component");

    let (mode, type_msg, is_void) = if is_custom_component(element, source) || is_vue_builtin_el {
        (options.html.component, "Vue.js custom components", false)
    } else {
        match element.namespace {
            Namespace::Html => {
                if is_void_tag(element.key) {
                    (options.html.void_elements, "HTML void elements", true)
                } else {
                    (options.html.normal, "HTML elements", false)
                }
            }
            Namespace::Svg => (options.svg, "SVG elements", false),
            Namespace::MathMl => (options.math, "MathML elements", false),
        }
    };

    match mode {
        SelfClosingMode::Always => {
            if !element.self_closing && is_element_empty_html(element, node_span, source) {
                let report_span = element.end_tag.map_or(node_span, |end| end.span);
                let close_pos = element.start_tag.end.saturating_sub(1);
                let edits = if source.as_bytes().get(close_pos as usize) == Some(&b'>') {
                    let prev_is_ws = close_pos > 0
                        && source[..close_pos as usize]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_whitespace);
                    let replacement = if prev_is_ws { "/>" } else { " />" };
                    vec![Edit {
                        start: close_pos,
                        end: node_span.end,
                        text: replacement.to_string(),
                    }]
                } else {
                    Vec::new()
                };
                out.push(Finding {
                    rule: RULE_HTML_SELF_CLOSING,
                    message: format!("Require self-closing on {type_msg} (<{raw_name}>)."),
                    start: report_span.start,
                    end: report_span.end,
                    edits,
                });
            }
        }
        SelfClosingMode::Never => {
            if element.self_closing {
                let slash_start = element.start_tag.end.saturating_sub(2);
                let slash_end = element.start_tag.end;
                let edits = if source.get(slash_start as usize..slash_end as usize) == Some("/>") {
                    if is_void {
                        vec![Edit { start: slash_start, end: slash_end, text: ">".to_string() }]
                    } else {
                        vec![Edit {
                            start: slash_start,
                            end: node_span.end,
                            text: format!("></{raw_name}>"),
                        }]
                    }
                } else {
                    Vec::new()
                };
                out.push(Finding {
                    rule: RULE_HTML_SELF_CLOSING,
                    message: format!("Disallow self-closing on {type_msg} (<{raw_name}/>)."),
                    start: slash_start,
                    end: slash_end,
                    edits,
                });
            }
        }
        SelfClosingMode::Any => {}
    }
}

fn is_element_empty_html(element: &Element<'_>, node_span: Span, source: &str) -> bool {
    let start = element.start_tag.end as usize;
    let end = element.end_tag.map_or(node_span.end, |e| e.span.start) as usize;
    if start >= end || end > source.len() {
        return true;
    }
    source[start..end].bytes().all(|b| matches!(b, b'\t' | b'\n' | b'\x0C' | b'\r' | b' '))
}

// ---------------------------------------------------------------------------
// `vue/no-negated-v-if-condition`
// ---------------------------------------------------------------------------

fn check_no_negated_v_if_condition(
    element: &Element<'_>,
    if_span: Span,
    following_siblings: &[(NodeId, &oxc_htmlish_parser::ast::Node<'_>)],
    source: &str,
    out: &mut Vec<Finding>,
) {
    let (if_attr, if_dir_name) = if let Some(a) = get_directive(element, source, "if") {
        (a, "if")
    } else if let Some(a) = get_directive(element, source, "else-if") {
        (a, "else-if")
    } else {
        return;
    };

    let Some(next_node) = following_siblings
        .iter()
        .find_map(|(_, n)| matches!(n.kind, NodeKind::Element(_)).then_some(*n))
    else {
        return;
    };
    let NodeKind::Element(else_el) = &next_node.kind else {
        return;
    };
    if has_v_pre(else_el, source) {
        return;
    }
    let Some(else_attr) = get_directive(else_el, source, "else") else {
        return;
    };

    let Some(val) = if_attr.value else {
        return;
    };
    let raw = val.span.slice(source);
    let leading_ws = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, trimmed) else {
        return;
    };
    let unwrapped = unwrap_parens(&expr);
    let converted = match unwrapped {
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
            let s = u.span;
            trimmed[s.start as usize + 1..s.end as usize].to_string()
        }
        Expression::BinaryExpression(b)
            if matches!(b.operator, BinaryOperator::Inequality | BinaryOperator::StrictInequality) =>
        {
            let ls = b.left.span();
            let rs = b.right.span();
            let left = &trimmed[ls.start as usize..ls.end as usize];
            let right = &trimmed[rs.start as usize..rs.end as usize];
            let op = if b.operator == BinaryOperator::Inequality { "==" } else { "===" };
            format!("{left} {op} {right}")
        }
        _ => return,
    };

    let expr_span = unwrapped.span();
    let base = val.span.start + u32::try_from(leading_ws).unwrap_or(0);
    let else_span = next_node.span;
    let if_dir_span = if_attr.span();
    let else_dir_span = else_attr.span();

    let if_text = if_span.slice(source);
    let else_text = else_span.slice(source);
    let new_if_dir = format!("v-{if_dir_name}=\"{converted}\"");
    let new_if_text = format!(
        "{}{new_if_dir}{}",
        &else_text[..(else_dir_span.start - else_span.start) as usize],
        &else_text[(else_dir_span.end - else_span.start) as usize..],
    );
    let new_else_text = format!(
        "{}v-else{}",
        &if_text[..(if_dir_span.start - if_span.start) as usize],
        &if_text[(if_dir_span.end - if_span.start) as usize..],
    );

    out.push(Finding {
        rule: RULE_NO_NEGATED_V_IF_CONDITION,
        message: "Unexpected negated condition in v-if with v-else.".to_string(),
        start: base + expr_span.start,
        end: base + expr_span.end,
        edits: vec![
            Edit { start: if_span.start, end: if_span.end, text: new_if_text },
            Edit { start: else_span.start, end: else_span.end, text: new_else_text },
        ],
    });
}

// ---------------------------------------------------------------------------
// `vue/no-useless-mustaches` & `vue/no-useless-v-bind`
// ---------------------------------------------------------------------------

struct UselessStringInfo {
    str_value: String,
    has_comment: bool,
    has_escape: bool,
}

fn analyze_useless_string(raw: &str) -> Option<UselessStringInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let allocator = Allocator::default();
    let expr = parse_expression(&allocator, trimmed).ok()?;
    let unwrapped = unwrap_parens(&expr);
    let expr_span = unwrapped.span();
    let expr_raw = trimmed[expr_span.start as usize..expr_span.end as usize].to_string();

    let (str_value, raw_inner) = match unwrapped {
        Expression::StringLiteral(lit) => {
            let val = lit.value.as_str()?.to_string();
            let inner = if expr_raw.len() >= 2 { &expr_raw[1..expr_raw.len() - 1] } else { "" };
            (val, inner)
        }
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
            let q = tpl.quasis.first()?;
            let val = q.value.cooked.as_ref()?.as_str()?.to_string();
            (val, q.value.raw.as_str())
        }
        _ => return None,
    };

    let has_comment = has_js_comment_outside_span(
        trimmed,
        expr_span.start as usize,
        expr_span.end as usize,
    );
    let has_escape = raw_inner != str_value && has_special_escape(raw_inner);

    Some(UselessStringInfo { str_value, has_comment, has_escape })
}

fn has_js_comment_outside_span(source: &str, expr_start: usize, expr_end: usize) -> bool {
    let before = &source[..expr_start.min(source.len())];
    let after = &source[expr_end.min(source.len())..];
    before.contains("//") || before.contains("/*") || after.contains("//") || after.contains("/*")
}

fn has_special_escape(raw: &str) -> bool {
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                None | Some('n' | 'r' | 'v' | 't' | 'b' | 'f' | 'u' | 'x') => return true,
                Some(_) => {}
            }
        }
    }
    false
}

fn check_no_useless_mustaches(
    interp_span: Span,
    source: &str,
    options: UselessStringOptions,
    out: &mut Vec<Finding>,
) {
    let expr_span = Interpolation::expression(interp_span);
    let raw_slice = expr_span.slice(source);
    let decoded = decode_mustache_char_refs(raw_slice);
    let Some(info) = analyze_useless_string(&decoded) else {
        return;
    };
    if options.ignore_includes_comment && info.has_comment {
        return;
    }
    if options.ignore_string_escape && info.has_escape {
        return;
    }

    let raw_expr_text = raw_slice.trim();
    let edits = if info.has_comment || info.has_escape {
        Vec::new()
    } else if let Some(inner) = strip_quotes_for_html(raw_expr_text)
        && !inner.contains('\n')
        && !inner.chars().next().is_some_and(char::is_whitespace)
        && !inner.chars().last().is_some_and(char::is_whitespace)
        && !has_unsafe_char_ref(inner)
    {
        let unescaped = unescape_backslash(inner);
        let replacement = unescaped.cow_replace('<', "&lt;");
        let char_before = source[..interp_span.start as usize].chars().next_back();
        let char_after = source[interp_span.end as usize..].chars().next();
        let mut combined = String::with_capacity(replacement.len() + 8);
        if let Some(c) = char_before {
            combined.push(c);
        }
        combined.push_str(&replacement);
        if let Some(c) = char_after {
            combined.push(c);
        }
        let can_start_mustache = combined.contains("{{");
        let after_starts_ref_char = replacement
            .chars()
            .next()
            .or(char_after)
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '#' | ';'));
        let can_join_ref = is_after_char_ref_start(source, interp_span.start as usize)
            && after_starts_ref_char;
        if can_start_mustache || can_join_ref {
            Vec::new()
        } else {
            vec![Edit {
                start: interp_span.start,
                end: interp_span.end,
                text: replacement.into_owned(),
            }]
        }
    } else {
        Vec::new()
    };

    out.push(Finding {
        rule: RULE_NO_USELESS_MUSTACHES,
        message: "Unexpected mustache interpolation with a string literal value.".to_string(),
        start: interp_span.start,
        end: interp_span.end,
        edits,
    });
}

/// Decode complete HTML character references (`&apos;`, `&quot;`, `&#39;`, `&#x22;`, `&lt;`, etc.)
/// inside a mustache interpolation before JS parsing, matching Vue's template tokenizer.
fn decode_mustache_char_refs(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(semi_rel) = input[i + 1..].find(';')
        {
            let body = &input[i + 1..i + 1 + semi_rel];
            if let Some(ch) = decode_char_ref_body(body) {
                out.push(ch);
                i += 1 + semi_rel + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().expect("valid UTF-8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_char_ref_body(body: &str) -> Option<char> {
    match body {
        "quot" | "QUOT" => Some('"'),
        "apos" => Some('\''),
        "amp" | "AMP" => Some('&'),
        "lt" | "LT" => Some('<'),
        "gt" | "GT" => Some('>'),
        "grave" => Some('`'),
        "bsol" => Some('\\'),
        _ => {
            let code = if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else if let Some(dec) = body.strip_prefix('#') {
                dec.parse::<u32>().ok()?
            } else {
                return None;
            };
            char::from_u32(code)
        }
    }
}

fn strip_quotes_for_html(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() >= 2
        && matches!(bytes[0], b'"' | b'\'' | b'`')
        && bytes[0] == bytes[bytes.len() - 1]
    {
        return Some(&text[1..text.len() - 1]);
    }
    let after_open = strip_leading_quote_or_ref(text)?;
    strip_trailing_quote_or_ref(after_open)
}

fn strip_leading_quote_or_ref(text: &str) -> Option<&str> {
    if let Some(rest) = text.strip_prefix(['"', '\'', '`']) {
        return Some(rest);
    }
    let rest = text.strip_prefix('&')?;
    let semi = rest.find(';')?;
    let body = &rest[..semi];
    matches!(decode_char_ref_body(body), Some('"' | '\'' | '`')).then_some(&rest[semi + 1..])
}

fn strip_trailing_quote_or_ref(text: &str) -> Option<&str> {
    if let Some(rest) = text.strip_suffix(['"', '\'', '`']) {
        return Some(rest);
    }
    let without_semi = text.strip_suffix(';')?;
    let amp = without_semi.rfind('&')?;
    let body = &without_semi[amp + 1..];
    matches!(decode_char_ref_body(body), Some('"' | '\'' | '`')).then_some(&text[..amp])
}

fn unescape_backslash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn has_unsafe_char_ref(text: &str) -> bool {
    if !text.contains('&') {
        return false;
    }
    if text.contains('\\') {
        return true;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            let Some(semi_rel) = text[i + 1..].find(';') else {
                return true;
            };
            let entity = &text[i + 1..i + 1 + semi_rel];
            if !is_complete_char_ref_body(entity) || is_backslash_entity(entity) {
                return true;
            }
            i += 1 + semi_rel + 1;
        } else {
            i += 1;
        }
    }
    false
}

fn is_complete_char_ref_body(body: &str) -> bool {
    if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
    } else if let Some(dec) = body.strip_prefix('#') {
        !dec.is_empty() && dec.bytes().all(|b| b.is_ascii_digit())
    } else {
        body.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && body.bytes().all(|b| b.is_ascii_alphanumeric())
    }
}

fn is_backslash_entity(body: &str) -> bool {
    if body.eq_ignore_ascii_case("bsol") {
        return true;
    }
    if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        return hex.trim_start_matches('0').eq_ignore_ascii_case("5c");
    }
    if let Some(dec) = body.strip_prefix('#') {
        return dec.trim_start_matches('0') == "92";
    }
    false
}

fn is_after_char_ref_start(source: &str, offset: usize) -> bool {
    let bytes = source.as_bytes();
    let mut idx = offset;
    while idx > 0 {
        idx -= 1;
        let b = bytes[idx];
        if b == b'&' {
            return true;
        }
        if !(b.is_ascii_alphanumeric() || b == b'_' || b == b'#') {
            return false;
        }
    }
    false
}

fn check_no_useless_v_bind(
    element: &Element<'_>,
    source: &str,
    options: UselessStringOptions,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "bind" | ":" | ".") || !dir.modifiers.is_empty() {
            continue;
        }
        let Some(arg) = dir.argument else {
            continue;
        };
        if arg.dynamic {
            continue;
        }
        let Some(val) = attr.value else {
            continue;
        };
        let Some(info) = analyze_useless_string(val.span.slice(source)) else {
            continue;
        };
        if options.ignore_includes_comment && info.has_comment {
            return;
        }
        if options.ignore_string_escape && info.has_escape {
            continue;
        }

        let edits = if info.has_comment || info.has_escape {
            Vec::new()
        } else {
            let val_span = quoted_value_span(val);
            let remove_end = arg.span.start;
            let attr_value = match val.quote {
                Quote::Double => format!("\"{}\"", info.str_value.cow_replace('"', "&quot;")),
                Quote::Single => format!("'{}'", info.str_value.cow_replace('\'', "&apos;")),
                Quote::None | Quote::Brace | Quote::Backtick => info
                    .str_value
                    .cow_replace('"', "&quot;")
                    .cow_replace('\'', "&apos;")
                    .into_owned(),
            };
            vec![
                Edit { start: attr.name.start, end: remove_end, text: String::new() },
                Edit { start: val_span.start, end: val_span.end, text: attr_value },
            ]
        };

        let span = attr.span();
        out.push(Finding {
            rule: RULE_NO_USELESS_V_BIND,
            message: "Unexpected `v-bind` with a string literal value.".to_string(),
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/no-useless-template-attributes`
// ---------------------------------------------------------------------------

fn check_no_useless_template_attributes(
    element: &Element<'_>,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let is_fragment_attr = |attr: &Attribute<'_>| -> bool {
        if let AttributeKind::Vue(dir) = &attr.kind {
            let canon = canonical_directive_name(dir.name.slice(source));
            if matches!(canon, "if" | "else" | "else-if" | "for" | "slot" | "slot-scope" | "scope")
            {
                return true;
            }
        }
        matches!(attr_key_name(attr, source), Some("slot" | "slot-scope" | "scope"))
    };

    if !element.attributes.iter().any(is_fragment_attr) {
        return;
    }

    for attr in &element.attributes {
        if is_fragment_attr(attr) || attr_key_name(attr, source) == Some("key") {
            continue;
        }
        let is_dir = matches!(attr.kind, AttributeKind::Vue(_));
        let span = attr.span();
        out.push(Finding {
            rule: RULE_NO_USELESS_TEMPLATE_ATTRIBUTES,
            message: if is_dir {
                "Unexpected useless directive on `<template>`.".to_string()
            } else {
                "Unexpected useless attribute on `<template>`.".to_string()
            },
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }
}

fn attr_key_name<'a>(attr: &Attribute<'a>, source: &'a str) -> Option<&'a str> {
    match &attr.kind {
        AttributeKind::Plain => Some(attr.name.slice(source)),
        AttributeKind::Vue(dir) => {
            if !matches!(dir.name.slice(source), "bind" | ":" | ".") {
                return None;
            }
            let arg = dir.argument?;
            (!arg.dynamic).then(|| arg.span.slice(source))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// `vue/no-literals-in-template`
// ---------------------------------------------------------------------------

fn check_no_literals_in_template(
    element: &Element<'_>,
    source: &str,
    options: &NoLiteralsInTemplateOptions,
    upper_vars: &[Vec<String>],
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        if !matches!(dir.name.slice(source), "bind" | ":" | ".") {
            continue;
        }
        let arg_name = dir.argument.and_then(|arg| (!arg.dynamic).then(|| arg.span.slice(source)));
        if matches!(arg_name, Some("class" | "style"))
            || arg_name.is_some_and(|name| options.ignores.is_match(name))
        {
            continue;
        }
        let Some(val) = attr.value else {
            continue;
        };
        let raw = val.span.slice(source);
        let leading_ws = raw.len() - raw.trim_start().len();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let allocator = Allocator::default();
        let Ok(expr) = parse_expression(&allocator, trimmed) else {
            continue;
        };
        let unwrapped = unwrap_parens(&expr);
        let kind_name = match unwrapped {
            Expression::ObjectExpression(_) => "object",
            Expression::ArrayExpression(_) => "array",
            Expression::FunctionExpression(_) => "function",
            Expression::ArrowFunctionExpression(_) => "arrow function",
            _ => continue,
        };

        let refs = collect_referenced_identifiers(unwrapped);
        let uses_upper_var = upper_vars
            .iter()
            .any(|scope| scope.iter().any(|var| refs.contains(var)));
        if uses_upper_var {
            continue;
        }

        let s = unwrapped.span();
        let base = val.span.start + u32::try_from(leading_ws).unwrap_or(0);
        out.push(Finding {
            rule: RULE_NO_LITERALS_IN_TEMPLATE,
            message: format!("Unexpected {kind_name} literal in template."),
            start: base + s.start,
            end: base + s.end,
            edits: Vec::new(),
        });
    }
}

fn collect_element_vars(element: &Element<'_>, source: &str) -> Vec<String> {
    let mut vars = Vec::new();
    for attr in &element.attributes {
        let Some(val) = attr.value else {
            continue;
        };
        match &attr.kind {
            AttributeKind::Vue(dir) => match dir.name.slice(source) {
                "for" => {
                    if let Some((lhs, _)) = split_v_for_raw(val.span.slice(source)) {
                        extract_v_for_binding_names(lhs, &mut vars);
                    }
                }
                "slot" | "#" => {
                    extract_slot_binding_names(val.span.slice(source), &mut vars);
                }
                _ => {}
            },
            AttributeKind::Plain
                if crate::sfc::is_plain_slot_scope_attr(element, attr, source) =>
            {
                extract_slot_binding_names(val.span.slice(source), &mut vars);
            }
            _ => {}
        }
    }
    vars
}

// ---------------------------------------------------------------------------
// `vue/mustache-interpolation-spacing`
// ---------------------------------------------------------------------------

fn check_mustache_spacing(
    interp_span: Span,
    source: &str,
    style: MustacheSpacingStyle,
    out: &mut Vec<Finding>,
) {
    let full = interp_span.slice(source);
    if !full.starts_with("{{") || !full.ends_with("}}") || full.len() < 4 {
        return;
    }
    let open_end = interp_span.start + 2;
    let close_start = interp_span.end - 2;
    let inner = &source[open_end as usize..close_start as usize];
    if inner.trim().is_empty() {
        return;
    }
    let leading = inner.len() - inner.trim_start().len();
    let trailing = inner.len() - inner.trim_end().len();
    let first_tok_start = open_end + u32::try_from(leading).unwrap_or(0);
    let last_tok_end = close_start - u32::try_from(trailing).unwrap_or(0);

    // ESLint only checks mustaches that have a parsed expression (not empty/comment-only).
    if is_empty_js(inner) {
        return;
    }

    match style {
        MustacheSpacingStyle::Always => {
            if leading == 0 {
                out.push(Finding {
                    rule: RULE_MUSTACHE_INTERPOLATION_SPACING,
                    message: "Expected 1 space after '{{', but not found.".to_string(),
                    start: interp_span.start,
                    end: open_end,
                    edits: vec![Edit { start: open_end, end: open_end, text: " ".to_string() }],
                });
            }
            if trailing == 0 {
                out.push(Finding {
                    rule: RULE_MUSTACHE_INTERPOLATION_SPACING,
                    message: "Expected 1 space before '}}', but not found.".to_string(),
                    start: close_start,
                    end: interp_span.end,
                    edits: vec![Edit {
                        start: close_start,
                        end: close_start,
                        text: " ".to_string(),
                    }],
                });
            }
        }
        MustacheSpacingStyle::Never => {
            if leading > 0 {
                out.push(Finding {
                    rule: RULE_MUSTACHE_INTERPOLATION_SPACING,
                    message: "Expected no space after '{{', but found.".to_string(),
                    start: interp_span.start,
                    end: first_tok_start,
                    edits: vec![Edit {
                        start: open_end,
                        end: first_tok_start,
                        text: String::new(),
                    }],
                });
            }
            if trailing > 0 {
                out.push(Finding {
                    rule: RULE_MUSTACHE_INTERPOLATION_SPACING,
                    message: "Expected no space before '}}', but found.".to_string(),
                    start: last_tok_end,
                    end: interp_span.end,
                    edits: vec![Edit {
                        start: last_tok_end,
                        end: close_start,
                        text: String::new(),
                    }],
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/no-multi-spaces`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct TemplateToken {
    start: u32,
    end: u32,
    is_js_comment: bool,
}

fn check_no_multi_spaces(
    root: &Root<'_>,
    source: &str,
    options: NoMultiSpacesOptions,
    out: &mut Vec<Finding>,
) {
    let mut token_lists: Vec<Vec<TemplateToken>> = Vec::new();
    for (id, node) in root.children(NodeId::DOCUMENT) {
        let NodeKind::Element(el) = &node.kind else {
            continue;
        };
        if el.key == "template" {
            let mut tokens = Vec::new();
            collect_template_tokens(root, id, source, &mut tokens);
            token_lists.push(tokens);
        } else {
            let mut start_tokens = Vec::new();
            collect_start_tag_tokens(el, source, false, &mut start_tokens);
            token_lists.push(start_tokens);
            if let Some(end_tag) = el.end_tag {
                let mut end_tokens = Vec::new();
                collect_end_tag_tokens(end_tag.span, source, &mut end_tokens);
                token_lists.push(end_tokens);
            }
        }
    }

    for tokens in token_lists {
        for idx in 1..tokens.len() {
            let prev = tokens[idx - 1];
            let curr = tokens[idx];
            if curr.start <= prev.end + 1 {
                continue;
            }
            let gap = &source[prev.end as usize..curr.start as usize];
            if gap.contains('\n') || gap.contains('\r') {
                continue;
            }
            let prev_text = &source[prev.start as usize..prev.end as usize];
            let curr_text = &source[curr.start as usize..curr.end as usize];
            if options.ignore_properties && (prev_text == ":" || curr_text == ":") {
                continue;
            }
            if options.ignore_eol_comments && curr.is_js_comment {
                let is_eol = match tokens.get(idx + 1) {
                    None => true,
                    Some(next) => {
                        let between = &source[curr.end as usize..next.start as usize];
                        between.contains('\n') || between.contains('\r')
                    }
                };
                if is_eol {
                    continue;
                }
            }
            out.push(Finding {
                rule: RULE_NO_MULTI_SPACES,
                message: format!("Multiple spaces found before '{curr_text}'."),
                start: prev.end,
                end: curr.start,
                edits: vec![Edit { start: prev.end, end: curr.start, text: " ".to_string() }],
            });
        }
    }
}

fn collect_template_tokens(
    root: &Root<'_>,
    node_id: NodeId,
    source: &str,
    out: &mut Vec<TemplateToken>,
) {
    let node = &root[node_id];
    match &node.kind {
        NodeKind::Element(el) => {
            let in_v_pre = has_v_pre(el, source);
            collect_start_tag_tokens(el, source, !in_v_pre, out);
            if !in_v_pre {
                for (child_id, _) in root.children(node_id) {
                    collect_template_tokens(root, child_id, source, out);
                }
            }
            if let Some(end_tag) = el.end_tag {
                collect_end_tag_tokens(end_tag.span, source, out);
            }
        }
        NodeKind::Interpolation(_) => {
            let s = node.span;
            if s.end >= s.start + 4 {
                out.push(TemplateToken { start: s.start, end: s.start + 2, is_js_comment: false });
                tokenize_js_with_comments(
                    &source[(s.start + 2) as usize..(s.end - 2) as usize],
                    s.start + 2,
                    out,
                );
                out.push(TemplateToken { start: s.end - 2, end: s.end, is_js_comment: false });
            }
        }
        NodeKind::Comment(_) => {
            // Mirror `vue-eslint-parser`: an HTML comment is a single `HTMLComment` token.
            out.push(TemplateToken {
                start: node.span.start,
                end: node.span.end,
                is_js_comment: false,
            });
        }
        NodeKind::Text(_) => {
            let raw = node.span.slice(source);
            let lead = raw.len() - raw.trim_start().len();
            let trail = raw.len() - raw.trim_end().len();
            if lead + trail < raw.len() {
                out.push(TemplateToken {
                    start: node.span.start + u32::try_from(lead).unwrap_or(0),
                    end: node.span.end - u32::try_from(trail).unwrap_or(0),
                    is_js_comment: false,
                });
            }
        }
        _ => {}
    }
}

fn collect_start_tag_tokens(
    el: &Element<'_>,
    source: &str,
    parse_directives: bool,
    out: &mut Vec<TemplateToken>,
) {
    let tag_open_end = el.name.end;
    out.push(TemplateToken { start: el.start_tag.start, end: tag_open_end, is_js_comment: false });

    for attr in &el.attributes {
        out.push(TemplateToken { start: attr.name.start, end: attr.name.end, is_js_comment: false });
        if let Some(val) = attr.value {
            let val_quoted = quoted_value_span(val);
            // Locate `=` between `attr.name.end` and `val_quoted.start`.
            let eq_region = &source[attr.name.end as usize..val_quoted.start as usize];
            if let Some(eq_rel) = eq_region.find('=') {
                let eq_pos = attr.name.end + u32::try_from(eq_rel).unwrap_or(0);
                out.push(TemplateToken { start: eq_pos, end: eq_pos + 1, is_js_comment: false });
            }
            if parse_directives && matches!(attr.kind, AttributeKind::Vue(_)) {
                if val.quote != Quote::None {
                    out.push(TemplateToken {
                        start: val_quoted.start,
                        end: val.span.start,
                        is_js_comment: false,
                    });
                }
                tokenize_js_with_comments(val.span.slice(source), val.span.start, out);
                if val.quote != Quote::None {
                    out.push(TemplateToken {
                        start: val.span.end,
                        end: val_quoted.end,
                        is_js_comment: false,
                    });
                }
            } else {
                out.push(TemplateToken {
                    start: val_quoted.start,
                    end: val_quoted.end,
                    is_js_comment: false,
                });
            }
        }
    }

    let close_len = if el.self_closing { 2 } else { 1 };
    let close_start = el.start_tag.end.saturating_sub(close_len);
    out.push(TemplateToken { start: close_start, end: el.start_tag.end, is_js_comment: false });
}

fn collect_end_tag_tokens(span: Span, source: &str, out: &mut Vec<TemplateToken>) {
    let raw = span.slice(source);
    if !raw.starts_with("</") || !raw.ends_with('>') {
        return;
    }
    let after_open = &raw[2..raw.len() - 1];
    let name_len = after_open.trim_end().len();
    out.push(TemplateToken {
        start: span.start,
        end: span.start + 2 + u32::try_from(name_len).unwrap_or(0),
        is_js_comment: false,
    });
    out.push(TemplateToken { start: span.end - 1, end: span.end, is_js_comment: false });
}

fn tokenize_js_with_comments(src: &str, base: u32, out: &mut Vec<TemplateToken>) {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            out.push(TemplateToken {
                start: base + u32::try_from(start).unwrap_or(0),
                end: base + u32::try_from(i).unwrap_or(0),
                is_js_comment: true,
            });
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            out.push(TemplateToken {
                start: base + u32::try_from(start).unwrap_or(0),
                end: base + u32::try_from(i).unwrap_or(0),
                is_js_comment: true,
            });
            continue;
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            let q = b;
            i += 1;
            while i < len && bytes[i] != q {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < len {
                i += 1;
            }
            out.push(TemplateToken {
                start: base + u32::try_from(start).unwrap_or(0),
                end: base + u32::try_from(i).unwrap_or(0),
                is_js_comment: false,
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b >= 0x80 {
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'$'
                    || bytes[i] >= 0x80)
            {
                i += 1;
            }
            out.push(TemplateToken {
                start: base + u32::try_from(start).unwrap_or(0),
                end: base + u32::try_from(i).unwrap_or(0),
                is_js_comment: false,
            });
            continue;
        }
        if b.is_ascii_digit() {
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            out.push(TemplateToken {
                start: base + u32::try_from(start).unwrap_or(0),
                end: base + u32::try_from(i).unwrap_or(0),
                is_js_comment: false,
            });
            continue;
        }
        let rem = &src[i..];
        let step = if rem.starts_with(">>>=") {
            4
        } else if rem.starts_with("===")
            || rem.starts_with("!==")
            || rem.starts_with("...")
            || rem.starts_with(">>>")
            || rem.starts_with("<<=")
            || rem.starts_with(">>=")
            || rem.starts_with("**=")
            || rem.starts_with("&&=")
            || rem.starts_with("||=")
            || rem.starts_with("??=")
        {
            3
        } else if rem.starts_with("==")
            || rem.starts_with("!=")
            || rem.starts_with("<=")
            || rem.starts_with(">=")
            || rem.starts_with("&&")
            || rem.starts_with("||")
            || rem.starts_with("??")
            || rem.starts_with("?.")
            || rem.starts_with("=>")
            || rem.starts_with("++")
            || rem.starts_with("--")
            || rem.starts_with("**")
            || rem.starts_with("<<")
            || rem.starts_with(">>")
            || rem.starts_with("+=")
            || rem.starts_with("-=")
            || rem.starts_with("*=")
            || rem.starts_with("/=")
            || rem.starts_with("%=")
            || rem.starts_with("&=")
            || rem.starts_with("|=")
            || rem.starts_with("^=")
        {
            2
        } else {
            src[i..].chars().next().map_or(1, char::len_utf8)
        };
        i += step;
        out.push(TemplateToken {
            start: base + u32::try_from(start).unwrap_or(0),
            end: base + u32::try_from(i).unwrap_or(0),
            is_js_comment: false,
        });
    }
}

fn quoted_value_span(val: oxc_htmlish_parser::ast::AttributeValue) -> Span {
    let q = u32::from(val.quote != Quote::None);
    Span::new(val.span.start.saturating_sub(q), val.span.end + q)
}

fn parse_single_object<T: Default + for<'de> Deserialize<'de>>(raw: &[Value]) -> Result<T, String> {
    if raw.is_empty() {
        return Ok(T::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
}
