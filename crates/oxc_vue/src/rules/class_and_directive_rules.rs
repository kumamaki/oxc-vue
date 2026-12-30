//! Class, security, and directive template rules:
//! - `vue/no-custom-modifiers-on-v-model`
//! - `vue/no-v-html`
//! - `vue/no-v-text`
//! - `vue/no-template-target-blank`
//! - `vue/no-multiple-objects-in-class`
//! - `vue/no-duplicate-class-names`
//! - `vue/prefer-separate-static-class`
//! - `vue/no-root-v-if`
//! - `vue/use-v-on-exact`

use cow_utils::CowUtils;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrayExpressionElement, BinaryOperator, Expression, ObjectPropertyKind, PropertyKey,
};
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Quote, Root},
};
use oxc_span::GetSpan;
use phf::{Set, phf_set};
use lazy_regex::regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

use crate::{
    Edit, Finding,
    expr::{parse_expression, unwrap_parens},
    sfc::{
        SfcDocument, get_directive, get_plain_attr, has_bind_directive, has_v_pre,
        is_custom_component,
    },
};

pub const RULE_NO_CUSTOM_MODIFIERS_ON_V_MODEL: &str = "vue/no-custom-modifiers-on-v-model";
pub const RULE_NO_V_HTML: &str = "vue/no-v-html";
pub const RULE_NO_V_TEXT: &str = "vue/no-v-text";
pub const RULE_NO_TEMPLATE_TARGET_BLANK: &str = "vue/no-template-target-blank";
pub const RULE_NO_MULTIPLE_OBJECTS_IN_CLASS: &str = "vue/no-multiple-objects-in-class";
pub const RULE_NO_DUPLICATE_CLASS_NAMES: &str = "vue/no-duplicate-class-names";
pub const RULE_PREFER_SEPARATE_STATIC_CLASS: &str = "vue/prefer-separate-static-class";
pub const RULE_NO_ROOT_V_IF: &str = "vue/no-root-v-if";
pub const RULE_USE_V_ON_EXACT: &str = "vue/use-v-on-exact";

static VALID_V_MODEL_MODIFIERS: Set<&'static str> = phf_set! { "lazy", "number", "trim" };
static SYSTEM_MODIFIERS: Set<&'static str> = phf_set! { "ctrl", "shift", "alt", "meta" };
static GLOBAL_MODIFIERS: Set<&'static str> = phf_set! {
    "stop", "prevent", "capture", "self", "once", "passive", "native",
};
static KEYBOARD_EVENTS: Set<&'static str> = phf_set! { "keydown", "keypress", "keyup" };

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawNoVHtmlOptions {
    ignore_pattern: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoVHtmlOptions {
    pub ignore_regex: Option<Regex>,
}

impl NoVHtmlOptions {
    /// Parse ESLint options `[{ ignorePattern?: string }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation or regex compilation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoVHtmlOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let ignore_regex = parsed
            .ignore_pattern
            .map(|pat| Regex::new(&pat).map_err(|error| error.to_string()))
            .transpose()?;
        Ok(Self { ignore_regex })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnforceDynamicLinks {
    #[default]
    Always,
    Never,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoTemplateTargetBlankOptions {
    pub allow_referrer: bool,
    pub enforce_dynamic_links: EnforceDynamicLinks,
}

impl NoTemplateTargetBlankOptions {
    /// Parse ESLint options `[{ allowReferrer?: boolean, enforceDynamicLinks?: "always" | "never" }]`.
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

#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "one enable field per template rule")]
pub struct ClassAndDirectiveConfig {
    pub no_custom_modifiers_on_v_model: bool,
    pub no_v_html: Option<NoVHtmlOptions>,
    pub no_v_text: bool,
    pub no_template_target_blank: Option<NoTemplateTargetBlankOptions>,
    pub no_multiple_objects_in_class: bool,
    pub no_duplicate_class_names: bool,
    pub prefer_separate_static_class: bool,
    pub no_root_v_if: bool,
    pub use_v_on_exact: bool,
}

impl ClassAndDirectiveConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_custom_modifiers_on_v_model
            || self.no_v_html.is_some()
            || self.no_v_text
            || self.no_template_target_blank.is_some()
            || self.no_multiple_objects_in_class
            || self.no_duplicate_class_names
            || self.prefer_separate_static_class
            || self.no_root_v_if
            || self.use_v_on_exact
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &ClassAndDirectiveConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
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

    if config.no_root_v_if {
        let root_elements: Vec<&Element<'_>> = root
            .children(template_id)
            .filter_map(|(_, node)| match &node.kind {
                NodeKind::Element(el) => Some(el.as_ref()),
                _ => None,
            })
            .collect();
        if root_elements.len() == 1
            && !has_v_pre(root_elements[0], doc.source)
            && get_directive(root_elements[0], doc.source, "if").is_some()
        {
            let tmpl_span = root[template_id].span;
            out.push(Finding {
                rule: RULE_NO_ROOT_V_IF,
                message: "`v-if` should not be used on root element without `v-else`.".to_string(),
                start: tmpl_span.start,
                end: tmpl_span.end,
                edits: Vec::new(),
            });
        }
    }

    walk_children(root, template_id, doc.source, config, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    config: &ClassAndDirectiveConfig,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }

        if config.use_v_on_exact && !element.attributes.is_empty() {
            check_use_v_on_exact(element, source, out);
        }

        for attr in &element.attributes {
            match &attr.kind {
                AttributeKind::Plain => {
                    let name = attr.name.slice(source);
                    if let Some(opts) = config.no_template_target_blank
                        && name == "target"
                        && attr
                            .value
                            .is_some_and(|v| v.span.slice(source).eq_ignore_ascii_case("_blank"))
                        && !has_secure_rel(element, source, opts.allow_referrer)
                        && (has_external_link(element, source)
                            || (opts.enforce_dynamic_links == EnforceDynamicLinks::Always
                                && has_bind_directive(element, source, "href")))
                    {
                        let span = attr.span();
                        out.push(Finding {
                            rule: RULE_NO_TEMPLATE_TARGET_BLANK,
                            message: "Using target=\"_blank\" without rel=\"noopener noreferrer\" is a security risk.".to_string(),
                            start: span.start,
                            end: span.end,
                            edits: Vec::new(),
                        });
                    }

                    if config.no_duplicate_class_names
                        && name == "class"
                        && let Some(val) = attr.value
                    {
                        let val_span = quoted_value_span(val);
                        report_duplicate_classes_in_raw(
                            val_span,
                            val.span.slice(source),
                            val_span.slice(source),
                            val.quote != Quote::None,
                            out,
                        );
                    }
                }
                AttributeKind::Vue(dir) => {
                    let dir_name = dir.name.slice(source);

                    if config.no_custom_modifiers_on_v_model
                        && dir_name == "model"
                        && is_custom_component(element, source)
                    {
                        for &modifier in &dir.modifiers {
                            let m = modifier.slice(source);
                            if !VALID_V_MODEL_MODIFIERS.contains(m) {
                                let span = attr.span();
                                out.push(Finding {
                                    rule: RULE_NO_CUSTOM_MODIFIERS_ON_V_MODEL,
                                    message: format!(
                                        "'v-model' directives don't support the modifier '{m}'."
                                    ),
                                    start: span.start,
                                    end: span.end,
                                    edits: Vec::new(),
                                });
                            }
                        }
                    }

                    if let Some(opts) = &config.no_v_html
                        && dir_name == "html"
                        && !v_html_is_ignored(attr, source, opts)
                    {
                        let span = attr.span();
                        out.push(Finding {
                            rule: RULE_NO_V_HTML,
                            message: "'v-html' directive can lead to XSS attack.".to_string(),
                            start: span.start,
                            end: span.end,
                            edits: Vec::new(),
                        });
                    }

                    if config.no_v_text && dir_name == "text" {
                        let span = attr.span();
                        out.push(Finding {
                            rule: RULE_NO_V_TEXT,
                            message: "Don't use 'v-text'.".to_string(),
                            start: span.start,
                            end: span.end,
                            edits: Vec::new(),
                        });
                    }

                    if matches!(dir_name, "bind" | ":" | ".")
                        && dir
                            .argument
                            .is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == "class")
                        && let Some(val) = attr.value
                    {
                        if config.no_multiple_objects_in_class {
                            check_no_multiple_objects_in_class(attr, val, source, out);
                        }
                        if config.no_duplicate_class_names {
                            check_dynamic_duplicate_class_names(element, val, source, out);
                        }
                        if config.prefer_separate_static_class
                            && dir_name != "."
                            && !dir
                                .modifiers
                                .iter()
                                .any(|m| matches!(m.slice(source), "attr" | "prop"))
                        {
                            check_prefer_separate_static_class(element, attr, val, source, out);
                        }
                    }
                }
                _ => {}
            }
        }

        walk_children(root, id, source, config, out);
    }
}

fn v_html_is_ignored(attr: &Attribute<'_>, source: &str, options: &NoVHtmlOptions) -> bool {
    let Some(regex) = &options.ignore_regex else {
        return false;
    };
    let Some(val) = attr.value else {
        return false;
    };
    let raw = val.span.slice(source).trim();
    if raw.is_empty() {
        return false;
    }
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, raw) else {
        return false;
    };
    match unwrap_parens(&expr) {
        Expression::Identifier(id) => regex.is_match(id.name.as_str()),
        other => {
            let s = other.span();
            regex.is_match(&raw[s.start as usize..s.end as usize])
        }
    }
}

fn has_secure_rel(element: &Element<'_>, source: &str, allow_referrer: bool) -> bool {
    element.attributes.iter().any(|attr| {
        if !matches!(attr.kind, AttributeKind::Plain) || attr.name.slice(source) != "rel" {
            return false;
        }
        let Some(val) = attr.value else {
            return false;
        };
        let lower = val.span.slice(source).cow_to_ascii_lowercase();
        let mut has_noopener = false;
        let mut has_noreferrer = false;
        for token in lower.split(' ') {
            if token == "noopener" {
                has_noopener = true;
            } else if token == "noreferrer" {
                has_noreferrer = true;
            }
        }
        has_noopener && (allow_referrer || has_noreferrer)
    })
}

fn has_external_link(element: &Element<'_>, source: &str) -> bool {
    element.attributes.iter().any(|attr| {
        if !matches!(attr.kind, AttributeKind::Plain) || attr.name.slice(source) != "href" {
            return false;
        }
        let Some(val) = attr.value else {
            return false;
        };
        let href = val.span.slice(source);
        if href.starts_with("//") {
            return true;
        }
        // Match `/^\w+:/`
        let bytes = href.as_bytes();
        let mut i = 0;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        i > 0 && bytes.get(i) == Some(&b':')
    })
}

fn check_no_multiple_objects_in_class(
    attr: &Attribute<'_>,
    val: oxc_htmlish_parser::ast::AttributeValue,
    source: &str,
    out: &mut Vec<Finding>,
) {
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, val.span.slice(source)) else {
        return;
    };
    let Expression::ArrayExpression(arr) = unwrap_parens(&expr) else {
        return;
    };
    let obj_count = arr
        .elements
        .iter()
        .filter(|el| {
            el.as_expression()
                .is_some_and(|e| matches!(unwrap_parens(e), Expression::ObjectExpression(_)))
        })
        .count();
    if obj_count > 1 {
        let span = attr.span();
        out.push(Finding {
            rule: RULE_NO_MULTIPLE_OBJECTS_IN_CLASS,
            message: "Unexpected multiple objects. Merge objects.".to_string(),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/no-duplicate-class-names`
// ---------------------------------------------------------------------------

fn quoted_value_span(val: oxc_htmlish_parser::ast::AttributeValue) -> Span {
    let q = u32::from(val.quote != Quote::None);
    Span::new(val.span.start.saturating_sub(q), val.span.end + q)
}

fn report_duplicate_classes_in_raw(
    report_span: Span,
    inner_text: &str,
    full_raw: &str,
    has_quotes: bool,
    out: &mut Vec<Finding>,
) -> Vec<String> {
    let class_names: Vec<&str> = inner_text.split_whitespace().collect();
    if class_names.len() <= 1 {
        return Vec::new();
    }
    let mut seen: FxHashSet<&str> = FxHashSet::default();
    let mut dup_order: Vec<String> = Vec::new();
    let mut dup_set: FxHashSet<&str> = FxHashSet::default();
    for name in class_names {
        if !seen.insert(name) && dup_set.insert(name) {
            dup_order.push(name.to_string());
        }
    }
    if dup_order.is_empty() {
        return Vec::new();
    }

    let plural = if dup_order.len() > 1 { "s" } else { "" };
    let names = dup_order.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
    let fixed = remove_duplicate_class_names(full_raw, has_quotes);
    out.push(Finding {
        rule: RULE_NO_DUPLICATE_CLASS_NAMES,
        message: format!("Duplicate class name{plural} {names}."),
        start: report_span.start,
        end: report_span.end,
        edits: vec![Edit { start: report_span.start, end: report_span.end, text: fixed }],
    });
    dup_order
}

fn remove_duplicate_class_names(raw: &str, has_quotes: bool) -> String {
    let (quote_prefix, inner, quote_suffix) = if has_quotes && raw.len() >= 2 {
        (&raw[..1], &raw[1..raw.len() - 1], &raw[raw.len() - 1..])
    } else {
        ("", raw, "")
    };

    // Split `inner` into alternating non-whitespace and whitespace runs.
    let mut tokens: Vec<&str> = Vec::new();
    let mut start = 0;
    let mut in_ws = inner.chars().next().is_some_and(char::is_whitespace);
    for (idx, ch) in inner.char_indices() {
        let ws = ch.is_whitespace();
        if ws != in_ws {
            if idx > start {
                tokens.push(&inner[start..idx]);
            }
            start = idx;
            in_ws = ws;
        }
    }
    if start < inner.len() {
        tokens.push(&inner[start..]);
    }

    let mut kept: Vec<String> = Vec::new();
    let mut used: FxHashSet<&str> = FxHashSet::default();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        if token.chars().all(char::is_whitespace) {
            if let Some(last) = kept.last_mut() {
                last.push_str(token);
            } else {
                kept.push(token.to_string());
            }
        } else if used.contains(token) {
            if !kept.is_empty()
                && i + 1 < tokens.len()
                && tokens[i + 1].chars().all(char::is_whitespace)
            {
                let next_ws = tokens[i + 1];
                for item in kept.iter_mut().rev() {
                    if !item.chars().all(char::is_whitespace) {
                        let first_word = item.split_whitespace().next().unwrap_or("");
                        *item = format!("{first_word}{next_ws}");
                        break;
                    }
                }
                i += 1;
            }
        } else {
            kept.push(token.to_string());
            used.insert(token);
        }
        i += 1;
    }

    let has_trailing_ws = inner.chars().last().is_some_and(char::is_whitespace);
    if !has_trailing_ws
        && let Some(last) = kept.last_mut()
        && !last.chars().all(char::is_whitespace)
    {
        let first_word = last.split_whitespace().next().unwrap_or("").to_string();
        *last = first_word;
    }

    format!("{quote_prefix}{}{quote_suffix}", kept.concat())
}

struct ExtractedClassNode<'a> {
    node_span: Span,
    parent_span: Span,
    raw_value: &'a str,
    full_raw: &'a str,
    has_quotes: bool,
    is_unconditional: bool,
    parent_id: usize,
    parent_is_concat: bool,
}

fn check_dynamic_duplicate_class_names(
    element: &Element<'_>,
    val: oxc_htmlish_parser::ast::AttributeValue,
    source: &str,
    out: &mut Vec<Finding>,
) {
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
    let base = val.span.start + u32::try_from(leading_ws).unwrap_or(0);
    let expr_full_span = Span::new(base, base + u32::try_from(trimmed.len()).unwrap_or(0));

    let static_classes: Option<FxHashSet<&str>> = get_plain_attr(element, source, "class")
        .and_then(|a| a.value)
        .map(|v| v.span.slice(source).split_whitespace().collect());

    let mut nodes = Vec::new();
    let mut next_parent_id = 1usize;
    extract_class_nodes(
        &expr,
        trimmed,
        base,
        expr_full_span,
        true,
        0,
        false,
        &mut next_parent_id,
        &mut nodes,
    );

    let mut reported: FxHashSet<String> = FxHashSet::default();
    let mut duplicates_in_expr: Vec<String> = Vec::new();
    let mut dup_expr_set: FxHashSet<String> = FxHashSet::default();
    let mut seen_unconditional: FxHashMap<String, Span> = FxHashMap::default();
    let mut collected: FxHashMap<String, (Span, bool, usize)> = FxHashMap::default();

    for item in &nodes {
        for dup in report_duplicate_classes_in_raw(
            item.node_span,
            item.raw_value,
            item.full_raw,
            item.has_quotes,
            out,
        ) {
            reported.insert(dup);
        }

        let class_names: Vec<&str> = item.raw_value.split_whitespace().collect();
        for &class_name in &class_names {
            if !reported.contains(class_name) {
                if let Some(&(_, existing_uncond, existing_parent_id)) = collected.get(class_name) {
                    let same_concat_parent =
                        item.parent_id != 0 && item.parent_is_concat && existing_parent_id == item.parent_id;
                    if (item.is_unconditional || same_concat_parent || existing_uncond)
                        && dup_expr_set.insert(class_name.to_string())
                    {
                        duplicates_in_expr.push(class_name.to_string());
                    }
                } else {
                    collected.insert(
                        class_name.to_string(),
                        (item.parent_span, item.is_unconditional, item.parent_id),
                    );
                }
                if item.is_unconditional {
                    if seen_unconditional.contains_key(class_name) {
                        if dup_expr_set.insert(class_name.to_string()) {
                            duplicates_in_expr.push(class_name.to_string());
                        }
                    } else {
                        seen_unconditional.insert(class_name.to_string(), item.parent_span);
                    }
                }
            }
        }

        if let Some(static_set) = &static_classes {
            let intersection: Vec<&str> =
                class_names.into_iter().filter(|n| static_set.contains(n)).collect();
            if !intersection.is_empty() {
                let plural = if intersection.len() > 1 { "s" } else { "" };
                let names =
                    intersection.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
                out.push(Finding {
                    rule: RULE_NO_DUPLICATE_CLASS_NAMES,
                    message: format!("Duplicate class name{plural} {names}."),
                    start: element.start_tag.start,
                    end: element.start_tag.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    for class_name in duplicates_in_expr {
        let report_span = seen_unconditional
            .get(&class_name)
            .copied()
            .or_else(|| collected.get(&class_name).map(|(s, _, _)| *s));
        if let Some(span) = report_span {
            out.push(Finding {
                rule: RULE_NO_DUPLICATE_CLASS_NAMES,
                message: format!("Duplicate class name '{class_name}'."),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "recursive AST extractor passes context directly")]
fn extract_class_nodes<'a>(
    expr: &'a Expression<'a>,
    trimmed: &'a str,
    base: u32,
    parent_span: Span,
    is_unconditional: bool,
    parent_id: usize,
    parent_is_concat: bool,
    next_id: &mut usize,
    out: &mut Vec<ExtractedClassNode<'a>>,
) {
    let expr = unwrap_parens(expr);
    let expr_span = expr.span();
    let sfc_span = Span::new(base + expr_span.start, base + expr_span.end);

    match expr {
        Expression::StringLiteral(lit) => {
            let Some(raw_value) = lit.value.as_str() else {
                return;
            };
            let full_raw = &trimmed[expr_span.start as usize..expr_span.end as usize];
            out.push(ExtractedClassNode {
                node_span: sfc_span,
                parent_span,
                raw_value,
                full_raw,
                has_quotes: true,
                is_unconditional,
                parent_id,
                parent_is_concat,
            });
        }
        Expression::ObjectExpression(obj) => {
            let my_id = *next_id;
            *next_id += 1;
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    continue;
                };
                let key_info: Option<(oxc_span::Span, &str, bool)> = match &p.key {
                    PropertyKey::StaticStringLiteral(lit) => {
                        lit.value.as_str().map(|v| (lit.span, v, true))
                    }
                    PropertyKey::StringLiteral(lit) => {
                        lit.value.as_str().map(|v| (lit.span, v, true))
                    }
                    PropertyKey::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
                        tpl.quasis.first().map(|q| (tpl.span, q.value.raw.as_str(), true))
                    }
                    _ => None,
                };
                if let Some((ks, raw_value, has_quotes)) = key_info {
                    let key_sfc = Span::new(base + ks.start, base + ks.end);
                    let full_raw = &trimmed[ks.start as usize..ks.end as usize];
                    let prop_sfc = Span::new(base + p.span.start, base + p.span.end);
                    out.push(ExtractedClassNode {
                        node_span: key_sfc,
                        parent_span: prop_sfc,
                        raw_value,
                        full_raw,
                        has_quotes,
                        is_unconditional: false,
                        parent_id: my_id,
                        parent_is_concat: false,
                    });
                }
            }
        }
        Expression::ArrayExpression(arr) => {
            let my_id = *next_id;
            *next_id += 1;
            for elem in &arr.elements {
                if let Some(el_expr) = elem.as_expression() {
                    extract_class_nodes(
                        el_expr,
                        trimmed,
                        base,
                        sfc_span,
                        is_unconditional,
                        my_id,
                        false,
                        next_id,
                        out,
                    );
                }
            }
        }
        Expression::ConditionalExpression(cond) => {
            let my_id = *next_id;
            *next_id += 1;
            extract_class_nodes(
                &cond.consequent, trimmed, base, sfc_span, false, my_id, false, next_id, out,
            );
            extract_class_nodes(
                &cond.alternate, trimmed, base, sfc_span, false, my_id, false, next_id, out,
            );
        }
        Expression::TemplateLiteral(tpl) => {
            let my_id = *next_id;
            *next_id += 1;
            for quasi in &tpl.quasis {
                let qs = quasi.span;
                // ESLint's `TemplateElement` range includes the opening `` ` `` or `}`.
                let q_start = qs.start.saturating_sub(1);
                let q_sfc = Span::new(base + q_start, base + qs.end);
                let full_raw = &trimmed[q_start as usize..qs.end as usize];
                out.push(ExtractedClassNode {
                    node_span: q_sfc,
                    parent_span: sfc_span,
                    raw_value: quasi.value.raw.as_str(),
                    full_raw,
                    has_quotes: false,
                    is_unconditional,
                    parent_id: my_id,
                    parent_is_concat: true,
                });
            }
            for sub in &tpl.expressions {
                extract_class_nodes(
                    sub,
                    trimmed,
                    base,
                    sfc_span,
                    is_unconditional,
                    my_id,
                    true,
                    next_id,
                    out,
                );
            }
        }
        Expression::BinaryExpression(bin) if bin.operator == BinaryOperator::Addition => {
            let my_id = *next_id;
            *next_id += 1;
            extract_class_nodes(
                &bin.left,
                trimmed,
                base,
                sfc_span,
                is_unconditional,
                my_id,
                true,
                next_id,
                out,
            );
            extract_class_nodes(
                &bin.right,
                trimmed,
                base,
                sfc_span,
                is_unconditional,
                my_id,
                true,
                next_id,
                out,
            );
        }
        Expression::LogicalExpression(log) => {
            let my_id = *next_id;
            *next_id += 1;
            extract_class_nodes(
                &log.left,
                trimmed,
                base,
                sfc_span,
                is_unconditional,
                my_id,
                false,
                next_id,
                out,
            );
            extract_class_nodes(
                &log.right, trimmed, base, sfc_span, false, my_id, false, next_id, out,
            );
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// `vue/prefer-separate-static-class`
// ---------------------------------------------------------------------------

enum StaticClassFixTarget {
    WholeDirective,
    ListItem { item_span: Span, is_sole_in_root: bool, list_span: Span, list_len: usize },
    TemplateQuasi,
}

struct StaticClassEntry {
    report_span: Span,
    class_name: String,
    fix_target: StaticClassFixTarget,
}

fn check_prefer_separate_static_class(
    element: &Element<'_>,
    attr: &Attribute<'_>,
    val: oxc_htmlish_parser::ast::AttributeValue,
    source: &str,
    out: &mut Vec<Finding>,
) {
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
    let base = val.span.start + u32::try_from(leading_ws).unwrap_or(0);
    let mut entries = Vec::new();
    collect_static_class_entries(&expr, base, true, &mut entries);

    let attr_span = attr.span();
    let existing_static = get_plain_attr(element, source, "class").and_then(|a| a.value);

    for entry in entries {
        let edits = build_separate_static_class_edits(
            &entry,
            attr_span,
            existing_static,
            source,
        );
        out.push(Finding {
            rule: RULE_PREFER_SEPARATE_STATIC_CLASS,
            message: format!(
                "Static class \"{}\" should be in a static `class` attribute.",
                entry.class_name
            ),
            start: entry.report_span.start,
            end: entry.report_span.end,
            edits,
        });
    }
}

fn collect_static_class_entries(
    expr: &Expression<'_>,
    base: u32,
    is_root: bool,
    out: &mut Vec<StaticClassEntry>,
) {
    let expr = unwrap_parens(expr);
    match expr {
        Expression::StringLiteral(lit) => {
            if let Some(val) = lit.value.as_str() {
                let s = lit.span;
                out.push(StaticClassEntry {
                    report_span: Span::new(base + s.start, base + s.end),
                    class_name: val.to_string(),
                    fix_target: StaticClassFixTarget::WholeDirective,
                });
            }
        }
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
            if let Some(quasi) = tpl.quasis.first()
                && let Some(cooked) = quasi.value.cooked.as_ref().and_then(|c| c.as_str())
            {
                let s = tpl.span;
                out.push(StaticClassEntry {
                    report_span: Span::new(base + s.start, base + s.end),
                    class_name: cooked.to_string(),
                    fix_target: StaticClassFixTarget::WholeDirective,
                });
            }
        }
        Expression::TemplateLiteral(tpl) => {
            let expr_count = tpl.expressions.len();
            for (idx, quasi) in tpl.quasis.iter().enumerate() {
                let Some(text) = quasi.value.cooked.as_ref().and_then(|c| c.as_str()) else {
                    continue;
                };
                let valid = !text.trim().is_empty()
                    && (idx == 0 || text.chars().next().is_some_and(char::is_whitespace))
                    && (idx == expr_count || text.chars().last().is_some_and(char::is_whitespace));
                if valid {
                    let s = quasi.span;
                    // ESLint's `TemplateElement` range includes the opening `` ` `` or `}`.
                    let q_start = s.start.saturating_sub(1);
                    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    out.push(StaticClassEntry {
                        report_span: Span::new(base + q_start, base + s.end),
                        class_name: normalized,
                        fix_target: StaticClassFixTarget::TemplateQuasi,
                    });
                }
            }
        }
        Expression::ArrayExpression(arr) => {
            let list_len = arr.elements.len();
            let list_span = Span::new(base + arr.span.start, base + arr.span.end);
            for elem in &arr.elements {
                let ArrayExpressionElement::SpreadElement(_) = elem else {
                    if let Some(el_expr) = elem.as_expression() {
                        let start_idx = out.len();
                        collect_static_class_entries(el_expr, base, false, out);
                        let el_s = el_expr.span();
                        let item_span = Span::new(base + el_s.start, base + el_s.end);
                        for added in &mut out[start_idx..] {
                            if matches!(added.fix_target, StaticClassFixTarget::WholeDirective) {
                                added.fix_target = StaticClassFixTarget::ListItem {
                                    item_span,
                                    is_sole_in_root: is_root && list_len == 1,
                                    list_span,
                                    list_len,
                                };
                            }
                        }
                    }
                    continue;
                };
            }
        }
        Expression::ObjectExpression(obj) => {
            let list_len = obj.properties.len();
            let list_span = Span::new(base + obj.span.start, base + obj.span.end);
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    continue;
                };
                if !matches!(unwrap_parens(&p.value), Expression::BooleanLiteral(b) if b.value) {
                    continue;
                }
                let key_info = match &p.key {
                    PropertyKey::StaticStringLiteral(lit) => {
                        lit.value.as_str().map(|s| (lit.span, s.to_string()))
                    }
                    PropertyKey::StaticIdentifier(id) => {
                        Some((id.span, id.name.as_str().to_string()))
                    }
                    _ => None,
                };
                if let Some((ks, class_name)) = key_info {
                    out.push(StaticClassEntry {
                        report_span: Span::new(base + ks.start, base + ks.end),
                        class_name,
                        fix_target: StaticClassFixTarget::ListItem {
                            item_span: Span::new(base + p.span.start, base + p.span.end),
                            is_sole_in_root: is_root && list_len == 1,
                            list_span,
                            list_len,
                        },
                    });
                }
            }
        }
        _ => {}
    }
}

fn build_separate_static_class_edits(
    entry: &StaticClassEntry,
    attr_span: Span,
    existing_static: Option<oxc_htmlish_parser::ast::AttributeValue>,
    source: &str,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut removed_whole_directive = false;

    match entry.fix_target {
        StaticClassFixTarget::TemplateQuasi => return Vec::new(),
        StaticClassFixTarget::WholeDirective => {
            edits.push(Edit { start: attr_span.start, end: attr_span.end, text: String::new() });
            removed_whole_directive = true;
        }
        StaticClassFixTarget::ListItem { item_span, is_sole_in_root, list_span, list_len } => {
            if is_sole_in_root {
                edits.push(Edit { start: attr_span.start, end: attr_span.end, text: String::new() });
                removed_whole_directive = true;
            } else {
                let target_span = if list_len == 1 { list_span } else { item_span };
                edits.push(remove_with_comma(target_span, source));
            }
        }
    }

    if let Some(static_val) = existing_static {
        let q_span = quoted_value_span(static_val);
        let existing_text = static_val.span.slice(source);
        edits.push(Edit {
            start: q_span.start,
            end: q_span.end,
            text: format!("\"{existing_text} {}\"", entry.class_name),
        });
    } else {
        let sep = if removed_whole_directive { "" } else { " " };
        edits.push(Edit {
            start: attr_span.start,
            end: attr_span.start,
            text: format!("class=\"{}\"{sep}", entry.class_name),
        });
    }

    edits
}

fn remove_with_comma(span: Span, source: &str) -> Edit {
    let bytes = source.as_bytes();
    let mut prev = span.start as usize;
    while prev > 0 && bytes[prev - 1].is_ascii_whitespace() {
        prev -= 1;
    }
    if prev > 0 && bytes[prev - 1] == b',' {
        return Edit {
            start: u32::try_from(prev - 1).unwrap_or(span.start),
            end: span.end,
            text: String::new(),
        };
    }

    let mut next = span.end as usize;
    while next < bytes.len() && bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    if next < bytes.len() && bytes[next] == b',' {
        let mut after_comma = next + 1;
        while after_comma < bytes.len() && bytes[after_comma].is_ascii_whitespace() {
            after_comma += 1;
        }
        if after_comma < bytes.len() && !matches!(bytes[after_comma], b']' | b'}') {
            return Edit {
                start: span.start,
                end: u32::try_from(after_comma).unwrap_or(span.end),
                text: String::new(),
            };
        }
    }

    Edit { start: span.start, end: span.end, text: String::new() }
}

// ---------------------------------------------------------------------------
// `vue/use-v-on-exact`
// ---------------------------------------------------------------------------

struct EventInfo<'a> {
    name: &'a str,
    key_span: Span,
    modifiers: Vec<&'a str>,
    has_handler: bool,
}

fn check_use_v_on_exact(element: &Element<'_>, source: &str, out: &mut Vec<Finding>) {
    let custom = is_custom_component(element, source);
    let mut events: Vec<EventInfo<'_>> = element
        .attributes
        .iter()
        .filter_map(|attr| {
            let AttributeKind::Vue(dir) = &attr.kind else {
                return None;
            };
            if !matches!(dir.name.slice(source), "on" | "@") {
                return None;
            }
            let modifiers: Vec<&str> = dir.modifiers.iter().map(|m| m.slice(source)).collect();
            if custom && !modifiers.contains(&"native") {
                return None;
            }
            let name = dir.argument.map_or("", |arg| arg.span.slice(source));
            Some(EventInfo {
                name,
                key_span: attr.name,
                modifiers,
                has_handler: attr.value.is_some(),
            })
        })
        .collect();

    if events.len() < 2 {
        return;
    }

    let mut groups: FxHashMap<&str, Vec<usize>> = FxHashMap::default();
    let mut group_order: Vec<&str> = Vec::new();
    for (idx, event) in events.iter().enumerate() {
        let entry = groups.entry(event.name).or_insert_with(|| {
            group_order.push(event.name);
            Vec::new()
        });
        entry.push(idx);
    }

    for group_name in group_order {
        let indices = &groups[group_name];
        let has_any_sys = indices
            .iter()
            .any(|&i| events[i].modifiers.iter().any(|m| SYSTEM_MODIFIERS.contains(m)));
        if !has_any_sys {
            continue;
        }

        let mut conflicted: Vec<usize> = Vec::new();
        for &base_idx in indices {
            for &evt_idx in indices {
                if !conflicted.contains(&evt_idx)
                    && has_conflicted_modifiers(&events[base_idx], &events[evt_idx])
                {
                    conflicted.push(evt_idx);
                }
            }
        }

        for idx in conflicted {
            let span = events[idx].key_span;
            out.push(Finding {
                rule: RULE_USE_V_ON_EXACT,
                message: "Consider using the '.exact' modifier.".to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
    events.clear();
}

fn has_conflicted_modifiers(base: &EventInfo<'_>, event: &EventInfo<'_>) -> bool {
    if event.key_span == base.key_span
        || event.modifiers.contains(&"exact")
        || (base.modifiers.contains(&"exact") && is_global_only_keyboard_stop(event))
    {
        return false;
    }
    let event_keys = sorted_modifier_join(&event.modifiers, |m| {
        !GLOBAL_MODIFIERS.contains(m) && !SYSTEM_MODIFIERS.contains(m)
    });
    let base_keys = sorted_modifier_join(&base.modifiers, |m| {
        !GLOBAL_MODIFIERS.contains(m) && !SYSTEM_MODIFIERS.contains(m)
    });
    if !event_keys.is_empty() && !base_keys.is_empty() && event_keys != base_keys {
        return false;
    }
    let event_sys = sorted_modifier_join(&event.modifiers, |m| SYSTEM_MODIFIERS.contains(m));
    let base_sys = sorted_modifier_join(&base.modifiers, |m| SYSTEM_MODIFIERS.contains(m));
    !base.modifiers.is_empty() && base_sys != event_sys && base_sys.contains(&event_sys)
}

fn is_global_only_keyboard_stop(event: &EventInfo<'_>) -> bool {
    KEYBOARD_EVENTS.contains(event.name)
        && event.modifiers.contains(&"stop")
        && !event.has_handler
        && event.modifiers.iter().all(|m| GLOBAL_MODIFIERS.contains(m))
}

fn sorted_modifier_join(modifiers: &[&str], pred: impl Fn(&str) -> bool) -> String {
    let mut matched: Vec<&str> = modifiers.iter().copied().filter(|m| pred(m)).collect();
    matched.sort_unstable();
    matched.join(",")
}
