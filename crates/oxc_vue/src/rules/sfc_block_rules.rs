//! SFC top-level block rules:
//! - `vue/block-lang`
//! - `vue/sfc-element-order` (`vue/block-order`)
//! - `vue/enforce-style-attribute`
//! - `vue/max-lines-per-block`
//! - `vue/max-template-depth`
//! - `vue/no-content-outside-block`
//! - `vue/no-empty-component-block`
//! - `vue/no-restricted-block`

use oxc_htmlish_parser::{
    Span,
    ast::{AttributeKind, Element, NodeId, NodeKind, Root},
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    regex_match::PatternMatcher,
    sfc::{SfcDocument, get_plain_attr, has_plain_attr},
};

pub const RULE_BLOCK_LANG: &str = "vue/block-lang";
pub const RULE_BLOCK_ORDER: &str = "vue/block-order";
pub const RULE_ENFORCE_STYLE_ATTRIBUTE: &str = "vue/enforce-style-attribute";
pub const RULE_MAX_LINES_PER_BLOCK: &str = "vue/max-lines-per-block";
pub const RULE_MAX_TEMPLATE_DEPTH: &str = "vue/max-template-depth";
pub const RULE_NO_CONTENT_OUTSIDE_BLOCK: &str = "vue/no-content-outside-block";
pub const RULE_NO_EMPTY_COMPONENT_BLOCK: &str = "vue/no-empty-component-block";
pub const RULE_NO_RESTRICTED_BLOCK: &str = "vue/no-restricted-block";

// ---------------------------------------------------------------------------
// Options: `vue/block-lang`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct BlockLangEntry {
    pub langs: Vec<String>,
    pub allow_no_lang: bool,
    pub required: bool,
}

#[derive(Debug, Clone)]
pub struct BlockLangOptions {
    pub blocks: Vec<(String, BlockLangEntry)>,
}

impl Default for BlockLangOptions {
    fn default() -> Self {
        Self {
            blocks: ["script", "template", "style"]
                .into_iter()
                .map(|name| {
                    (
                        name.to_string(),
                        BlockLangEntry { langs: Vec::new(), allow_no_lang: true, required: false },
                    )
                })
                .collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawBlockLangRule {
    lang: Option<LangValue>,
    allow_no_lang: bool,
    required: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum LangValue {
    Single(String),
    Multiple(Vec<String>),
}

fn default_langs_for_block(block: &str) -> &'static [&'static str] {
    match block {
        "template" => &["html"],
        "style" => &["css"],
        "script" => &["js", "javascript"],
        _ => &[],
    }
}

impl BlockLangOptions {
    /// Parse ESLint options `[{ [blockName]: { lang?, allowNoLang?, required? } }]`.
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
        let Some(map) = raw[0].as_object() else {
            return Err("Expected an options object for vue/block-lang.".to_string());
        };
        if map.is_empty() {
            return Err("Expected at least one block configuration.".to_string());
        }

        let mut blocks = Vec::with_capacity(map.len());
        for (block_name, val) in map {
            if block_name.is_empty() || block_name.chars().any(char::is_whitespace) {
                return Err(format!("Invalid block name '{block_name}'."));
            }
            let parsed: RawBlockLangRule =
                serde_json::from_value(val.clone()).map_err(|error| error.to_string())?;
            let raw_langs = match parsed.lang {
                Some(LangValue::Single(s)) => vec![s],
                Some(LangValue::Multiple(v)) => v,
                None => Vec::new(),
            };
            let defaults = default_langs_for_block(block_name);
            let mut langs = Vec::new();
            let mut has_default = false;
            for l in raw_langs {
                if defaults.contains(&l.as_str()) {
                    has_default = true;
                } else if !langs.contains(&l) {
                    langs.push(l);
                }
            }
            let entry = if langs.is_empty() {
                BlockLangEntry { langs, allow_no_lang: true, required: parsed.required }
            } else {
                BlockLangEntry {
                    langs,
                    allow_no_lang: has_default || parsed.allow_no_lang,
                    required: parsed.required,
                }
            };
            blocks.push((block_name.clone(), entry));
        }

        Ok(Self { blocks })
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/sfc-element-order` (`vue/block-order`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct BlockSelector {
    pub tag: Option<String>,
    pub attrs: Vec<AttrMatcher>,
    pub negated: Vec<Self>,
}

#[derive(Debug, Clone)]
pub struct AttrMatcher {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BlockOrderEntry {
    pub selector: BlockSelector,
    pub index: usize,
}

#[derive(Debug, Clone)]
pub struct BlockOrderOptions {
    pub entries: Vec<BlockOrderEntry>,
}

impl Default for BlockOrderOptions {
    fn default() -> Self {
        let mut entries = Vec::new();
        for (idx, group) in [vec!["script", "template"], vec!["style"]].into_iter().enumerate() {
            for sel in group {
                entries.push(BlockOrderEntry { selector: parse_block_selector(sel), index: idx });
            }
        }
        Self { entries }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBlockOrderOptions {
    order: Option<Vec<OrderItem>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum OrderItem {
    Single(String),
    Group(Vec<String>),
}

impl BlockOrderOptions {
    /// Parse ESLint options `[{ order?: (string | string[])[] }]`.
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
        let parsed: RawBlockOrderOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let Some(order) = parsed.order else {
            return Ok(Self::default());
        };
        let mut entries = Vec::new();
        for (idx, item) in order.into_iter().enumerate() {
            match item {
                OrderItem::Single(sel) => {
                    entries.push(BlockOrderEntry {
                        selector: parse_block_selector(&sel),
                        index: idx,
                    });
                }
                OrderItem::Group(group) => {
                    for sel in group {
                        entries.push(BlockOrderEntry {
                            selector: parse_block_selector(&sel),
                            index: idx,
                        });
                    }
                }
            }
        }
        Ok(Self { entries })
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/enforce-style-attribute`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleAttrKind {
    Plain,
    Scoped,
    Module,
}

impl StyleAttrKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Scoped => "scoped",
            Self::Module => "module",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawEnforceStyleOptions {
    allow: Option<Vec<StyleAttrKind>>,
}

#[derive(Debug, Clone)]
pub struct EnforceStyleAttributeOptions {
    pub allows_plain: bool,
    pub allows_scoped: bool,
    pub allows_module: bool,
    pub allowed_display: String,
}

impl Default for EnforceStyleAttributeOptions {
    fn default() -> Self {
        Self {
            allows_plain: false,
            allows_scoped: true,
            allows_module: false,
            allowed_display: "scoped".to_string(),
        }
    }
}

impl EnforceStyleAttributeOptions {
    /// Parse ESLint options `[{ allow?: ("plain" | "scoped" | "module")[] }]`.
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
        let parsed: RawEnforceStyleOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let Some(allow) = parsed.allow else {
            return Ok(Self::default());
        };
        if allow.is_empty() {
            return Err("`allow` must contain at least one item.".to_string());
        }
        let allows_plain = allow.contains(&StyleAttrKind::Plain);
        let allows_scoped = allow.contains(&StyleAttrKind::Scoped);
        let allows_module = allow.contains(&StyleAttrKind::Module);
        let mut names: Vec<&str> = allow.iter().map(|k| k.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        Ok(Self {
            allows_plain,
            allows_scoped,
            allows_module,
            allowed_display: names.join(", "),
        })
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/max-lines-per-block` & `vue/max-template-depth`
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct MaxLinesPerBlockOptions {
    pub style: Option<usize>,
    pub template: Option<usize>,
    pub script: Option<usize>,
    pub skip_blank_lines: bool,
}

impl MaxLinesPerBlockOptions {
    /// Parse ESLint options `[{ style?, template?, script?, skipBlankLines? }]`.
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
        let parsed: Self =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        if parsed.style == Some(0) || parsed.template == Some(0) || parsed.script == Some(0) {
            return Err("Line limits must be >= 1.".to_string());
        }
        Ok(parsed)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaxTemplateDepthOptions {
    pub max_depth: Option<usize>,
}

impl MaxTemplateDepthOptions {
    /// Parse ESLint options `[{ maxDepth: integer >= 1 }]`.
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
        let parsed: Self =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        match parsed.max_depth {
            Some(0) => Err("`maxDepth` must be >= 1.".to_string()),
            None => Err("`maxDepth` is required.".to_string()),
            Some(_) => Ok(parsed),
        }
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/no-restricted-block`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RestrictedBlockEntry {
    pub matcher: PatternMatcher,
    pub message: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedBlockOptions {
    pub entries: Vec<RestrictedBlockEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedBlockObj {
    element: String,
    message: Option<String>,
}

impl NoRestrictedBlockOptions {
    /// Parse ESLint variadic options `[string | { element, message? }, ...]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if let Some(s) = item.as_str() {
                let matcher = PatternMatcher::compile(&[s.to_string()])?;
                entries.push(RestrictedBlockEntry { matcher, message: None });
            } else {
                let obj: RawRestrictedBlockObj =
                    serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
                if obj.message.as_deref() == Some("") {
                    return Err("`message` must not be empty.".to_string());
                }
                let matcher = PatternMatcher::compile(&[obj.element])?;
                entries.push(RestrictedBlockEntry { matcher, message: obj.message });
            }
        }
        Ok(Self { entries })
    }
}

// ---------------------------------------------------------------------------
// Config & Entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SfcBlockConfig {
    pub block_lang: Option<BlockLangOptions>,
    pub block_order: Option<BlockOrderOptions>,
    pub enforce_style_attribute: Option<EnforceStyleAttributeOptions>,
    pub max_lines_per_block: Option<MaxLinesPerBlockOptions>,
    pub max_template_depth: Option<MaxTemplateDepthOptions>,
    pub no_content_outside_block: bool,
    pub no_empty_component_block: bool,
    pub no_restricted_block: Option<NoRestrictedBlockOptions>,
}

impl SfcBlockConfig {
    pub const fn any_enabled(&self) -> bool {
        self.block_lang.is_some()
            || self.block_order.is_some()
            || self.enforce_style_attribute.is_some()
            || self.max_lines_per_block.is_some()
            || self.max_template_depth.is_some()
            || self.no_content_outside_block
            || self.no_empty_component_block
            || self.no_restricted_block.is_some()
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &SfcBlockConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
        return;
    }
    let Some(root) = &doc.root else {
        return;
    };
    let source = doc.source;

    let top_blocks: Vec<(NodeId, Span, &Element<'_>)> = root
        .children(NodeId::DOCUMENT)
        .filter_map(|(id, node)| match &node.kind {
            NodeKind::Element(el) => Some((id, node.span, el.as_ref())),
            _ => None,
        })
        .collect();

    if let Some(opts) = &config.block_lang {
        check_block_lang(&top_blocks, source, opts, out);
    }
    if let Some(opts) = &config.block_order {
        check_block_order(&top_blocks, source, opts, out);
    }
    if let Some(opts) = &config.enforce_style_attribute {
        check_enforce_style_attribute(&top_blocks, source, opts, out);
    }
    if let Some(opts) = config.max_lines_per_block {
        check_max_lines_per_block(&top_blocks, source, opts, out);
    }
    if let Some(opts) = config.max_template_depth
        && let Some(limit) = opts.max_depth
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        check_max_template_depth(root, tmpl_id, 0, limit, out);
    }
    if config.no_content_outside_block {
        check_no_content_outside_block(root, source, out);
    }
    if config.no_empty_component_block {
        check_no_empty_component_block(root, &top_blocks, source, out);
    }
    if let Some(opts) = &config.no_restricted_block {
        check_no_restricted_block(&top_blocks, source, opts, out);
    }
}

// ---------------------------------------------------------------------------
// Rule checks
// ---------------------------------------------------------------------------

fn check_block_lang(
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    options: &BlockLangOptions,
    out: &mut Vec<Finding>,
) {
    let opt_map: FxHashMap<&str, &BlockLangEntry> =
        options.blocks.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let mut existing_blocks: FxHashSet<&str> = FxHashSet::default();

    for &(_, _, element) in top_blocks {
        let tag = element.key;
        existing_blocks.insert(tag);
        let Some(&entry) = opt_map.get(tag) else {
            continue;
        };
        let lang_attr = get_plain_attr(element, source, "lang");
        let Some(attr) = lang_attr else {
            if !entry.allow_no_lang {
                out.push(Finding {
                    rule: RULE_BLOCK_LANG,
                    message: format!("The 'lang' attribute of '<{tag}>' is missing."),
                    start: element.start_tag.start,
                    end: element.start_tag.end,
                    edits: Vec::new(),
                });
            }
            continue;
        };
        let Some(val) = attr.value else {
            if !entry.allow_no_lang {
                out.push(Finding {
                    rule: RULE_BLOCK_LANG,
                    message: format!("The 'lang' attribute of '<{tag}>' is missing."),
                    start: element.start_tag.start,
                    end: element.start_tag.end,
                    edits: Vec::new(),
                });
            }
            continue;
        };
        let lang_val = val.span.slice(source);
        if entry.langs.iter().any(|l| l == lang_val) {
            continue;
        }
        let allows = format_allows_lang_phrase(&entry.langs);
        let message = if !entry.allow_no_lang {
            format!("Only {allows} can be used for the 'lang' attribute of '<{tag}>'.")
        } else if entry.langs.is_empty() {
            if default_langs_for_block(tag).contains(&lang_val) {
                format!(
                    "Do not explicitly specify the default language for the 'lang' attribute of '<{tag}>'."
                )
            } else {
                format!("Do not specify the 'lang' attribute of '<{tag}>'.")
            }
        } else {
            format!(
                "Only {allows} can be used for the 'lang' attribute of '<{tag}>'. Or, not specifying the 'lang' attribute is allowed."
            )
        };
        let span = attr.span();
        out.push(Finding {
            rule: RULE_BLOCK_LANG,
            message,
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }

    for (tag, entry) in &options.blocks {
        if entry.required && !existing_blocks.contains(tag.as_str()) {
            out.push(Finding {
                rule: RULE_BLOCK_LANG,
                message: format!("The '<{tag}>' block is missing."),
                start: 0,
                end: 0,
                edits: Vec::new(),
            });
        }
    }
}

fn format_allows_lang_phrase(langs: &[String]) -> String {
    let quoted: Vec<String> = langs.iter().map(|s| format!("'{s}'")).collect();
    match quoted.len() {
        0 => String::new(),
        1 => quoted[0].clone(),
        n => format!("{}, and {}", quoted[..n - 1].join(", "), quoted[n - 1]),
    }
}

fn check_block_order(
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    options: &BlockOrderOptions,
    out: &mut Vec<Finding>,
) {
    let ordered: Vec<(usize, Span, &Element<'_>)> = top_blocks
        .iter()
        .filter_map(|&(_, span, el)| {
            options
                .entries
                .iter()
                .find(|entry| selector_matches(&entry.selector, el, source))
                .map(|entry| (entry.index, span, el))
        })
        .collect();

    for (idx, &(expected_index, span, element)) in ordered.iter().enumerate() {
        let mut earlier_unordered: Vec<(usize, Span, &Element<'_>)> = ordered[..idx]
            .iter()
            .copied()
            .filter(|&(prev_index, _, _)| expected_index < prev_index)
            .collect();
        earlier_unordered.sort_by_key(|&(prev_index, _, _)| prev_index);
        let Some(&(_, first_span, first_el)) = earlier_unordered.first() else {
            continue;
        };

        let el_attrs = format_block_attrs(element, source);
        let first_attrs = format_block_attrs(first_el, source);
        let el_attrs_part = if el_attrs.is_empty() { String::new() } else { format!(" {el_attrs}") };
        let first_attrs_part =
            if first_attrs.is_empty() { String::new() } else { format!(" {first_attrs}") };
        let line = line_number_at(source, first_span.start);

        // Compute the reordered top-level blocks and emit minimal replacements.
        let mut fixed_spans: Vec<Span> = Vec::with_capacity(top_blocks.len());
        for &(_, blk_span, _) in top_blocks {
            if blk_span == first_span {
                fixed_spans.push(span);
                fixed_spans.push(blk_span);
            } else if blk_span != span {
                fixed_spans.push(blk_span);
            }
        }
        let mut edits = Vec::new();
        for i in (0..top_blocks.len()).rev() {
            let orig_span = top_blocks[i].1;
            let new_span = fixed_spans[i];
            if orig_span != new_span {
                edits.push(Edit {
                    start: orig_span.start,
                    end: orig_span.end,
                    text: new_span.slice(source).to_string(),
                });
            }
        }

        out.push(Finding {
            rule: RULE_BLOCK_ORDER,
            message: format!(
                "'<{}{}>' should be above '<{}{}>' on line {line}.",
                element.key, el_attrs_part, first_el.key, first_attrs_part
            ),
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

fn format_block_attrs(element: &Element<'_>, source: &str) -> String {
    element
        .attributes
        .iter()
        .map(|attr| {
            if !matches!(attr.kind, AttributeKind::Plain) {
                return String::new();
            }
            let name = attr.name.slice(source);
            match attr.value {
                Some(val) if !val.span.slice(source).is_empty() => {
                    format!("{name}={}", val.span.slice(source))
                }
                _ => name.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn check_enforce_style_attribute(
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    options: &EnforceStyleAttributeOptions,
    out: &mut Vec<Finding>,
) {
    for &(_, span, element) in top_blocks {
        if element.name.slice(source) != "style" {
            continue;
        }
        let scoped = has_plain_attr(element, source, "scoped");
        let module = has_plain_attr(element, source, "module");
        let plain = !scoped && !module;

        if !options.allows_plain && plain {
            out.push(Finding {
                rule: RULE_ENFORCE_STYLE_ATTRIBUTE,
                message: format!(
                    "Plain <style> tags are not allowed. Allowed: {}.",
                    options.allowed_display
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            return;
        }
        if !options.allows_scoped && scoped {
            out.push(Finding {
                rule: RULE_ENFORCE_STYLE_ATTRIBUTE,
                message: format!(
                    "The scoped attribute is not allowed. Allowed: {}.",
                    options.allowed_display
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            return;
        }
        if !options.allows_module && module {
            out.push(Finding {
                rule: RULE_ENFORCE_STYLE_ATTRIBUTE,
                message: format!(
                    "The module attribute is not allowed. Allowed: {}.",
                    options.allowed_display
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            return;
        }
    }
}

fn check_max_lines_per_block(
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    options: MaxLinesPerBlockOptions,
    out: &mut Vec<Finding>,
) {
    for &(_, span, element) in top_blocks {
        let limit = match element.key {
            "template" => options.template,
            "script" => options.script,
            "style" => options.style,
            _ => None,
        };
        let Some(limit) = limit else {
            continue;
        };
        let start_line = line_number_at(source, span.start);
        let end_line = line_number_at(source, span.end);
        let mut line_count = end_line.saturating_sub(start_line).saturating_sub(1);
        if options.skip_blank_lines {
            let block_text = span.slice(source);
            let blank_count = block_text.split('\n').filter(|line| line.trim().is_empty()).count();
            line_count = line_count.saturating_sub(blank_count);
        }
        if line_count > limit {
            out.push(Finding {
                rule: RULE_MAX_LINES_PER_BLOCK,
                message: format!(
                    "Block has too many lines ({line_count}). Maximum allowed is {limit}."
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

fn check_max_template_depth(
    root: &Root<'_>,
    parent: NodeId,
    depth: usize,
    limit: usize,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        if !matches!(node.kind, NodeKind::Element(_)) {
            continue;
        }
        let child_depth = depth + 1;
        if child_depth > limit {
            out.push(Finding {
                rule: RULE_MAX_TEMPLATE_DEPTH,
                message: format!(
                    "Element is nested too deeply (depth of {child_depth}, maximum allowed is {limit})."
                ),
                start: node.span.start,
                end: node.span.end,
                edits: Vec::new(),
            });
        }
        check_max_template_depth(root, id, child_depth, limit, out);
    }
}

fn check_no_content_outside_block(root: &Root<'_>, source: &str, out: &mut Vec<Finding>) {
    for (_, node) in root.children(NodeId::DOCUMENT) {
        if !matches!(node.kind, NodeKind::Text(_)) {
            continue;
        }
        let raw = node.span.slice(source);
        let leading = raw.len() - raw.trim_start().len();
        if leading == raw.len() {
            continue;
        }
        let trailing = raw.len() - raw.trim_end().len();
        let start = node.span.start + u32::try_from(leading).unwrap_or(0);
        let end = node.span.end - u32::try_from(trailing).unwrap_or(0);
        out.push(Finding {
            rule: RULE_NO_CONTENT_OUTSIDE_BLOCK,
            message: "Unexpected content outside of the top-level blocks. It is dropped by the compiler.".to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    }
}

fn check_no_empty_component_block(
    root: &Root<'_>,
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    out: &mut Vec<Finding>,
) {
    for &(id, span, element) in top_blocks {
        if !matches!(element.key, "template" | "script" | "style") {
            continue;
        }
        if get_plain_attr(element, source, "src")
            .and_then(|a| a.value)
            .is_some_and(|v| !v.span.slice(source).is_empty())
        {
            continue;
        }

        let children: Vec<_> = root.children(id).collect();
        let is_empty = children.is_empty()
            || (children.len() == 1
                && matches!(children[0].1.kind, NodeKind::Text(_))
                && children[0].1.span.slice(source).trim().is_empty());
        if is_empty {
            out.push(Finding {
                rule: RULE_NO_EMPTY_COMPONENT_BLOCK,
                message: format!("`<{}>` is empty. Empty block is not allowed.", element.key),
                start: span.start,
                end: span.end,
                edits: vec![Edit { start: span.start, end: span.end, text: String::new() }],
            });
        }
    }
}

fn check_no_restricted_block(
    top_blocks: &[(NodeId, Span, &Element<'_>)],
    source: &str,
    options: &NoRestrictedBlockOptions,
    out: &mut Vec<Finding>,
) {
    for &(_, _, element) in top_blocks {
        let raw_name = element.name.slice(source);
        if let Some(entry) = options.entries.iter().find(|e| e.matcher.is_match(raw_name)) {
            let message = entry
                .message
                .clone()
                .unwrap_or_else(|| format!("Using `<{raw_name}>` is not allowed."));
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_BLOCK,
                message,
                start: element.start_tag.start,
                end: element.start_tag.end,
                edits: Vec::new(),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers: CSS block selector matching & line numbers
// ---------------------------------------------------------------------------

fn line_number_at(source: &str, byte_offset: u32) -> usize {
    let idx = (byte_offset as usize).min(source.len());
    source[..idx].bytes().filter(|&b| b == b'\n').count() + 1
}

fn parse_block_selector(raw: &str) -> BlockSelector {
    let mut s = raw.trim();
    let mut tag = None;
    let mut attrs = Vec::new();
    let mut negated = Vec::new();

    // Leading tag name (e.g. `script`, `style`, `template`, `i18n`, `*`).
    let tag_end = s.find(['[', ':']).unwrap_or(s.len());
    let tag_part = s[..tag_end].trim();
    if !tag_part.is_empty() && tag_part != "*" {
        tag = Some(tag_part.to_string());
    }
    s = &s[tag_end..];

    while !s.is_empty() {
        if let Some(rest) = s.strip_prefix(":not(") {
            if let Some(close) = find_matching_paren(rest) {
                let inner = &rest[..close];
                for part in inner.split(',') {
                    negated.push(parse_block_selector(part));
                }
                s = &rest[close + 1..];
                continue;
            }
            break;
        }
        if let Some(rest) = s.strip_prefix('[') {
            if let Some(close) = rest.find(']') {
                let inner = rest[..close].trim();
                if let Some(eq) = inner.find('=') {
                    let attr_name = inner[..eq].trim().to_string();
                    let val_raw = inner[eq + 1..].trim();
                    let val = val_raw
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .or_else(|| val_raw.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                        .unwrap_or(val_raw)
                        .to_string();
                    attrs.push(AttrMatcher { name: attr_name, value: Some(val) });
                } else if !inner.is_empty() {
                    attrs.push(AttrMatcher { name: inner.to_string(), value: None });
                }
                s = &rest[close + 1..];
                continue;
            }
            break;
        }
        // Skip unrecognized token without splitting multi-byte UTF-8 characters.
        let Some(ch) = s.chars().next() else {
            break;
        };
        s = &s[ch.len_utf8()..];
    }

    BlockSelector { tag, attrs, negated }
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1u32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn selector_matches(sel: &BlockSelector, element: &Element<'_>, source: &str) -> bool {
    if let Some(tag) = &sel.tag
        && element.key != tag
        && element.name.slice(source) != tag
    {
        return false;
    }
    for attr_req in &sel.attrs {
        let Some(attr) = get_plain_attr(element, source, &attr_req.name) else {
            return false;
        };
        if let Some(expected_val) = &attr_req.value {
            let actual = attr.value.map_or("", |v| v.span.slice(source));
            if actual != expected_val {
                return false;
            }
        }
    }
    for neg in &sel.negated {
        if selector_matches(neg, element, source) {
            return false;
        }
    }
    true
}
