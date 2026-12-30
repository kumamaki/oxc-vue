//! Native Vue Single-File Component block extraction backed by `oxc-htmlish-parser`.

use oxc_allocator::Allocator;
use oxc_htmlish_parser::{
    Dialect, Parser, Span,
    ast::{Attribute, AttributeKind, Element, ElementKind, Namespace, NodeId, NodeKind, Root},
};

use crate::tags::{HTML_TAGS, MATHML_TAGS, SVG_TAGS};

/// A parsed Vue SFC document with direct access to its `oxc-htmlish-parser` AST
/// (when parseable) plus extracted top-level blocks.
pub struct SfcDocument<'a> {
    pub source: &'a str,
    pub root: Option<Root<'a>>,
    pub template: Option<TemplateBlock<'a>>,
    pub scripts: Vec<ScriptBlock<'a>>,
    pub styles: Vec<StyleBlock<'a>>,
    /// True when the template contains an unclosed `<!--` comment or `<![CDATA[` section.
    pub has_invalid_eof: bool,
    /// When prefix recovery stopped at a mismatched closing tag (e.g. `</div>`), its start offset.
    pub recovery_cut_offset: Option<u32>,
}

/// Top-level `<script>` or `<script setup>` block metadata.
pub struct ScriptBlock<'a> {
    pub start_tag: Span,
    pub block_span: Span,
    pub content_span: Span,
    pub content: &'a str,
    pub setup: bool,
    pub lang: Option<&'a str>,
}

/// Top-level `<template>` block metadata.
pub struct TemplateBlock<'a> {
    pub node_id: Option<NodeId>,
    /// Span of the inner template content (between `>` of `<template>` and `</template>` or EOF).
    pub content_span: Span,
    pub content: &'a str,
    pub lang: Option<&'a str>,
}

/// Top-level `<style>` block metadata.
pub struct StyleBlock<'a> {
    pub content_span: Span,
    pub content: &'a str,
}

impl<'a> SfcDocument<'a> {
    /// Parse a `.vue` SFC using `oxc-htmlish-parser`'s `Dialect::Vue`.
    ///
    /// When the template has malformed markup that `oxc-htmlish-parser` stops on,
    /// `root` is `None` and we fall back to a lightweight top-level block scanner
    /// (skipping `<script>` / `<style>` bodies and HTML comments) so rules like
    /// `vue/no-parsing-error` still receive the `<template>` and `<style>` slices.
    pub fn parse(allocator: &'a Allocator, source: &'a str) -> Self {
        if let Ok(root) = Parser::new(allocator, source, Dialect::Vue).parse()
            && root.vue.sfc
        {
            let mut template = None;
            let mut scripts = Vec::new();
            let mut styles = Vec::new();

            for (id, node) in root.children(NodeId::DOCUMENT) {
                let NodeKind::Element(element) = &node.kind else {
                    continue;
                };
                if element.kind != ElementKind::RootBlock {
                    continue;
                }
                let content_span = block_content_span(element, source.len());
                let content = content_span.slice(source);
                match element.key {
                    "template" if template.is_none() => {
                        let lang = plain_attr_value(element, source, "lang");
                        template =
                            Some(TemplateBlock { node_id: Some(id), content_span, content, lang });
                    }
                    "script" => {
                        let setup = has_plain_attr(element, source, "setup");
                        let lang = plain_attr_value(element, source, "lang");
                        scripts.push(ScriptBlock {
                            start_tag: element.start_tag,
                            block_span: node.span,
                            content_span,
                            content,
                            setup,
                            lang,
                        });
                    }
                    "style" => {
                        styles.push(StyleBlock { content_span, content });
                    }
                    _ => {}
                }
            }

            return Self {
                source,
                root: Some(root),
                template,
                scripts,
                styles,
                has_invalid_eof: false,
                recovery_cut_offset: None,
            };
        }

        // Fallback block scan for malformed SFCs (e.g. unclosed `<tr>` before `</template>` or `<!-->`).
        let (mut template, scripts, styles) = scan_top_level_blocks_fallback(source);
        let has_invalid_eof =
            template.as_ref().is_some_and(|tmpl| template_has_unclosed_comment_or_cdata(tmpl.content));

        // If `oxc-htmlish-parser` only failed because `</template>` or an outer element
        // (e.g. `</ul>` over unclosed `<li>`) closed over an unclosed child, reparsing the
        // prefix up to `</template>` (or the first mismatched end tag) recovers the AST
        // while preserving exact SFC byte offsets.
        let mut root = None;
        let mut recovery_cut_offset = None;
        if let Some(tmpl) = &mut template
            && tmpl.lang.is_none_or(|lang| lang.eq_ignore_ascii_case("html"))
        {
            let prefix_end = tmpl.content_span.end as usize;
            let partial = match Parser::new(allocator, &source[..prefix_end], Dialect::Vue).parse()
            {
                Ok(parsed) => Some(parsed),
                Err(diag) => {
                    let cut = (diag.span.start as usize).min(prefix_end);
                    recovery_cut_offset = Some(to_u32(cut));
                    (cut > tmpl.content_span.start as usize)
                        .then(|| Parser::new(allocator, &source[..cut], Dialect::Vue).parse().ok())
                        .flatten()
                }
            };
            if let Some(partial_root) = partial
                && partial_root.vue.sfc
            {
                let found_id = partial_root.children(NodeId::DOCUMENT).find_map(|(id, node)| {
                    matches!(
                        &node.kind,
                        NodeKind::Element(el)
                            if el.kind == ElementKind::RootBlock && el.key == "template"
                    )
                    .then_some(id)
                });
                if let Some(id) = found_id {
                    tmpl.node_id = Some(id);
                    root = Some(partial_root);
                }
            }
        }

        Self { source, root, template, scripts, styles, has_invalid_eof, recovery_cut_offset }
    }
}

/// Whether `element` carries a `v-pre` directive (disabling Vue compilation on its subtree).
pub fn has_v_pre(element: &Element<'_>, source: &str) -> bool {
    element.attributes.iter().any(|attr| {
        matches!(&attr.kind, AttributeKind::Vue(dir) if dir.name.slice(source) == "pre")
            || (matches!(attr.kind, AttributeKind::Plain) && attr.name.slice(source) == "v-pre")
    })
}

/// Whether `element` has an `is`, `:is`, `v-bind:is`, or `v-is` attribute/directive.
pub fn has_is_attribute(element: &Element<'_>, source: &str) -> bool {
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

/// Whether `element` represents a custom Vue component (non-platform tag or carries `is`/`v-is`).
pub fn is_custom_component(element: &Element<'_>, source: &str) -> bool {
    is_custom_component_with_ns(element, source, false)
}

/// Whether `element` is a custom component, matching `eslint-plugin-vue`'s `isCustomComponent`.
pub fn is_custom_component_with_ns(
    element: &Element<'_>,
    source: &str,
    ignore_element_namespaces: bool,
) -> bool {
    if has_is_attribute(element, source) {
        return true;
    }
    let raw_name = element.name.slice(source);
    let is_html = HTML_TAGS.contains(raw_name);
    let is_svg = SVG_TAGS.contains(raw_name);
    let is_math = MATHML_TAGS.contains(raw_name);
    if ignore_element_namespaces {
        !is_html && !is_svg && !is_math
    } else {
        match element.namespace {
            Namespace::Html => !is_html,
            Namespace::Svg => !is_svg,
            Namespace::MathMl => !is_math,
        }
    }
}

/// Find a plain (non-directive) attribute by exact name.
pub fn get_plain_attr<'a>(
    element: &'a Element<'a>,
    source: &str,
    name: &str,
) -> Option<&'a Attribute<'a>> {
    element
        .attributes
        .iter()
        .find(|attr| matches!(attr.kind, AttributeKind::Plain) && attr.name.slice(source) == name)
}

/// Find a Vue directive by canonical name (`"if"`, `"for"`, `"bind"`, `"on"`, `"slot"`, etc.).
pub fn get_directive<'a>(
    element: &'a Element<'a>,
    source: &str,
    name: &str,
) -> Option<&'a Attribute<'a>> {
    element.attributes.iter().find(|attr| is_directive(attr, source, name))
}

/// Find a `v-bind:<arg>` or `:<arg>` (static argument) directive on `element`.
pub fn get_bind_directive<'a>(
    element: &'a Element<'a>,
    source: &str,
    arg_name: &str,
) -> Option<&'a Attribute<'a>> {
    element.attributes.iter().find(|attr| {
        let AttributeKind::Vue(dir) = &attr.kind else {
            return false;
        };
        matches!(dir.name.slice(source), "bind" | ":" | ".")
            && dir
                .argument
                .is_some_and(|arg| !arg.dynamic && arg.span.slice(source) == arg_name)
    })
}

/// Whether `attr` is the named Vue directive (accounting for `:`, `.`, `@`, `#` shorthands).
pub fn is_directive(attr: &Attribute<'_>, source: &str, name: &str) -> bool {
    let AttributeKind::Vue(dir) = &attr.kind else {
        return false;
    };
    let raw = dir.name.slice(source);
    match name {
        "bind" => matches!(raw, "bind" | ":" | "."),
        "on" => matches!(raw, "on" | "@"),
        "slot" => matches!(raw, "slot" | "#"),
        other => raw == other,
    }
}

/// Canonical directive name (`"bind"`, `"on"`, `"slot"`, or the raw name after `v-`).
pub fn canonical_directive_name(raw: &str) -> &str {
    match raw {
        ":" | "." => "bind",
        "@" => "on",
        "#" => "slot",
        other => other,
    }
}

/// Whether `element` carries a `v-bind:<arg>` or `:<arg>` (static argument) directive.
pub fn has_bind_directive(element: &Element<'_>, source: &str, arg_name: &str) -> bool {
    get_bind_directive(element, source, arg_name).is_some()
}

/// Whether `element` carries a plain (non-directive) attribute named `name`.
pub fn has_plain_attr(element: &Element<'_>, source: &str, name: &str) -> bool {
    get_plain_attr(element, source, name).is_some()
}

fn block_content_span(element: &Element<'_>, source_len: usize) -> Span {
    let start = element.start_tag.end;
    let end = match element.end_tag {
        Some(tag) => tag.span.start,
        None if element.self_closing => start,
        None => to_u32(source_len),
    };
    Span::new(start, end.max(start))
}

fn plain_attr_value<'a>(element: &Element<'_>, source: &'a str, name: &str) -> Option<&'a str> {
    element.attributes.iter().find_map(|attr| {
        if !matches!(attr.kind, AttributeKind::Plain) {
            return None;
        }
        (attr.name.slice(source) == name).then(|| attr.value.map(|val| val.span.slice(source)))?
    })
}

fn template_has_unclosed_comment_or_cdata(content: &str) -> bool {
    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            let mut j = i + 4;
            let mut closed = false;
            while j + 2 < bytes.len() {
                if bytes[j..].starts_with(b"-->") {
                    i = j + 3;
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return true;
            }
            continue;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            let mut j = i + 9;
            let mut closed = false;
            while j + 2 < bytes.len() {
                if bytes[j..].starts_with(b"]]>") {
                    i = j + 3;
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// Top-level SFC block scanner used when `oxc-htmlish-parser` bails on a syntax error.
///
/// Properly skips HTML comments, `<script>...</script>`, and `<style>...</style>` so
/// strings like `<script>const s = "<template><"</script>` are never mistaken for a
/// `<template>` block.
fn scan_top_level_blocks_fallback(
    source: &str,
) -> (Option<TemplateBlock<'_>>, Vec<ScriptBlock<'_>>, Vec<StyleBlock<'_>>) {
    let bytes = source.as_bytes();
    let mut template = None;
    let mut scripts = Vec::new();
    let mut styles = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            i = skip_html_comment(bytes, i);
            continue;
        }
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let mut tag_end = tag_start;
        while tag_end < bytes.len()
            && (bytes[tag_end].is_ascii_alphanumeric() || bytes[tag_end] == b'-')
        {
            tag_end += 1;
        }
        let tag = &source[tag_start..tag_end];
        if tag.is_empty() {
            i += 1;
            continue;
        }
        let Some(open_close) = find_tag_close(bytes, tag_end) else {
            break;
        };
        let body_start = open_close + 1;
        let self_closing = open_close > tag_end && bytes[open_close - 1] == b'/';

        if tag.eq_ignore_ascii_case("script") {
            if self_closing {
                i = body_start;
            } else if let Some((body_end, after_end)) =
                find_raw_end_tag(bytes, body_start, b"script")
            {
                let attrs = &source[tag_end..open_close];
                let content_span = Span::new(to_u32(body_start), to_u32(body_end));
                scripts.push(ScriptBlock {
                    start_tag: Span::new(to_u32(i), to_u32(body_start)),
                    block_span: Span::new(to_u32(i), to_u32(after_end)),
                    content_span,
                    content: &source[body_start..body_end],
                    setup: attrs.split_whitespace().any(|tok| tok == "setup"),
                    lang: extract_lang_from_open_tag(attrs),
                });
                i = after_end;
            } else {
                i = bytes.len();
            }
            continue;
        }

        if tag.eq_ignore_ascii_case("style") {
            if self_closing {
                i = body_start;
            } else if let Some((body_end, after_end)) =
                find_raw_end_tag(bytes, body_start, b"style")
            {
                let content_span = Span::new(to_u32(body_start), to_u32(body_end));
                styles.push(StyleBlock { content_span, content: &source[body_start..body_end] });
                i = after_end;
            } else {
                i = bytes.len();
            }
            continue;
        }

        if tag.eq_ignore_ascii_case("template") && template.is_none() {
            if self_closing {
                let content_span = Span::new(to_u32(body_start), to_u32(body_start));
                template = Some(TemplateBlock {
                    node_id: None,
                    content_span,
                    content: "",
                    lang: extract_lang_from_open_tag(&source[tag_end..open_close]),
                });
                i = body_start;
                continue;
            }
            let lang = extract_lang_from_open_tag(&source[tag_end..open_close]);
            let (body_end, after_end) = find_matching_template_end(source, body_start);
            let content_span = Span::new(to_u32(body_start), to_u32(body_end));
            template = Some(TemplateBlock {
                node_id: None,
                content_span,
                content: &source[body_start..body_end],
                lang,
            });
            i = after_end;
            continue;
        }

        i = body_start;
    }

    (template, scripts, styles)
}

fn skip_html_comment(bytes: &[u8], start: usize) -> usize {
    if bytes.get(start + 4) == Some(&b'>') {
        return start + 5;
    }
    if bytes.get(start + 4..start + 6) == Some(b"->") {
        return start + 6;
    }
    let mut i = start + 4;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"-->") {
            return i + 3;
        }
        if bytes[i..].starts_with(b"--!>") {
            return i + 4;
        }
        i += 1;
    }
    bytes.len()
}

fn find_tag_close(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (None, q @ (b'\'' | b'"')) => quote = Some(q),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_raw_end_tag(bytes: &[u8], mut i: usize, tag_lower: &[u8]) -> Option<(usize, usize)> {
    while i + 2 + tag_lower.len() < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes
                .get(i + 2..i + 2 + tag_lower.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(tag_lower))
        {
            let after_name = i + 2 + tag_lower.len();
            if let Some(gt_rel) = bytes[after_name..].iter().position(|&b| b == b'>')
                && bytes[after_name..after_name + gt_rel].iter().all(u8::is_ascii_whitespace)
            {
                return Some((i, after_name + gt_rel + 1));
            }
        }
        i += 1;
    }
    None
}

/// Find the closing `</template>` matching a top-level `<template>`, tracking nested
/// `<template>` elements while respecting malformed comments (`<!-->`, `--!>`).
/// Returns `(body_end, next_cursor)` — falling back to `(source.len(), source.len())`
/// when `<template>` is unclosed.
fn find_matching_template_end(source: &str, body_start: usize) -> (usize, usize) {
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            i = skip_html_comment(bytes, i);
            continue;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            i = bytes[i + 9..]
                .windows(3)
                .position(|w| w == b"]]>")
                .map_or(bytes.len(), |end| i + 9 + end + 3);
            continue;
        }
        if bytes[i] == b'<' {
            if bytes.get(i + 1) == Some(&b'/')
                && bytes.get(i + 2..i + 10).is_some_and(|s| s.eq_ignore_ascii_case(b"template"))
                && bytes.get(i + 10).is_some_and(|&b| b == b'>' || b.is_ascii_whitespace())
                && let Some(gt_rel) = bytes[i + 10..].iter().position(|&b| b == b'>')
            {
                depth -= 1;
                if depth == 0 {
                    return (i, i + 10 + gt_rel + 1);
                }
                i += 10 + gt_rel + 1;
                continue;
            }
            if bytes.get(i + 1..i + 9).is_some_and(|s| s.eq_ignore_ascii_case(b"template"))
                && bytes
                    .get(i + 9)
                    .is_some_and(|&b| b == b'>' || b.is_ascii_whitespace() || b == b'/')
                && let Some(close) = find_tag_close(bytes, i + 9)
            {
                if bytes[close - 1] != b'/' {
                    depth += 1;
                }
                i = close + 1;
                continue;
            }
        }
        i += 1;
    }
    (source.len(), source.len())
}

fn extract_lang_from_open_tag(attrs: &str) -> Option<&str> {
    let idx = attrs.find("lang")?;
    let rest = attrs[idx + 4..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    if let Some(q) = rest.chars().next().filter(|&c| c == '"' || c == '\'') {
        let inner = &rest[1..];
        inner.find(q).map(|end| &inner[..end])
    } else {
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
            .unwrap_or(rest.len());
        Some(&rest[..end])
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
