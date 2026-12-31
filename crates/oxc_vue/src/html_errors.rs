//! Native WHATWG HTML5 + Vue template parse-error scanner for `vue/no-parsing-error`.
//!
//! Directly implements the 36 error-code checks expected by `eslint-plugin-vue`'s
//! `vue/no-parsing-error` in a single lossless pass over the `<template>` body
//! (plus `<style>` `v-bind(...)` validation) using workspace `oxc_parser`.

use cow_utils::CowUtils;
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    expr::{expression_syntax_error_offset, v_for_syntax_error_offset},
    html_entities::{is_known_named_entity, is_legacy_entity_without_semicolon},
    sfc::{SfcDocument, StyleBlock},
    tags::{RAW_TEXT_TAGS, is_html_tag, is_void_tag},
};

const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

const fn default_true() -> bool {
    true
}

/// Configuration for `vue/no-parsing-error` matching `eslint-plugin-vue`'s 36 flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct NoParsingErrorOptions {
    #[serde(default = "default_true")]
    pub abrupt_closing_of_empty_comment: bool,
    #[serde(default = "default_true")]
    pub absence_of_digits_in_numeric_character_reference: bool,
    #[serde(default = "default_true")]
    pub cdata_in_html_content: bool,
    #[serde(default = "default_true")]
    pub character_reference_outside_unicode_range: bool,
    #[serde(default = "default_true")]
    pub control_character_in_input_stream: bool,
    #[serde(default = "default_true")]
    pub control_character_reference: bool,
    #[serde(default = "default_true")]
    pub duplicate_attribute: bool,
    #[serde(default = "default_true")]
    pub end_tag_with_attributes: bool,
    #[serde(default = "default_true")]
    pub end_tag_with_trailing_solidus: bool,
    #[serde(default = "default_true")]
    pub eof_before_tag_name: bool,
    #[serde(default = "default_true")]
    pub eof_in_cdata: bool,
    #[serde(default = "default_true")]
    pub eof_in_comment: bool,
    #[serde(default = "default_true")]
    pub eof_in_tag: bool,
    #[serde(default = "default_true")]
    pub incorrectly_closed_comment: bool,
    #[serde(default = "default_true")]
    pub incorrectly_opened_comment: bool,
    #[serde(default = "default_true")]
    pub invalid_first_character_of_tag_name: bool,
    #[serde(default = "default_true")]
    pub missing_attribute_value: bool,
    #[serde(default = "default_true")]
    pub missing_end_tag_name: bool,
    #[serde(default = "default_true")]
    pub missing_semicolon_after_character_reference: bool,
    #[serde(default = "default_true")]
    pub missing_whitespace_between_attributes: bool,
    #[serde(default = "default_true")]
    pub nested_comment: bool,
    #[serde(default)]
    pub non_void_html_element_start_tag_with_trailing_solidus: bool,
    #[serde(default = "default_true")]
    pub noncharacter_character_reference: bool,
    #[serde(default = "default_true")]
    pub noncharacter_in_input_stream: bool,
    #[serde(default = "default_true")]
    pub null_character_reference: bool,
    #[serde(default = "default_true")]
    pub surrogate_character_reference: bool,
    #[serde(default = "default_true")]
    pub surrogate_in_input_stream: bool,
    #[serde(default = "default_true")]
    pub unexpected_character_in_attribute_name: bool,
    #[serde(default = "default_true")]
    pub unexpected_character_in_unquoted_attribute_value: bool,
    #[serde(default = "default_true")]
    pub unexpected_equals_sign_before_attribute_name: bool,
    #[serde(default = "default_true")]
    pub unexpected_null_character: bool,
    #[serde(default = "default_true")]
    pub unexpected_question_mark_instead_of_tag_name: bool,
    #[serde(default = "default_true")]
    pub unexpected_solidus_in_tag: bool,
    #[serde(default = "default_true")]
    pub unknown_named_character_reference: bool,
    #[serde(default = "default_true")]
    pub x_invalid_end_tag: bool,
    #[serde(default = "default_true")]
    pub x_invalid_namespace: bool,
}

impl Default for NoParsingErrorOptions {
    fn default() -> Self {
        Self {
            abrupt_closing_of_empty_comment: true,
            absence_of_digits_in_numeric_character_reference: true,
            cdata_in_html_content: true,
            character_reference_outside_unicode_range: true,
            control_character_in_input_stream: true,
            control_character_reference: true,
            duplicate_attribute: true,
            end_tag_with_attributes: true,
            end_tag_with_trailing_solidus: true,
            eof_before_tag_name: true,
            eof_in_cdata: true,
            eof_in_comment: true,
            eof_in_tag: true,
            incorrectly_closed_comment: true,
            incorrectly_opened_comment: true,
            invalid_first_character_of_tag_name: true,
            missing_attribute_value: true,
            missing_end_tag_name: true,
            missing_semicolon_after_character_reference: true,
            missing_whitespace_between_attributes: true,
            nested_comment: true,
            non_void_html_element_start_tag_with_trailing_solidus: false,
            noncharacter_character_reference: true,
            noncharacter_in_input_stream: true,
            null_character_reference: true,
            surrogate_character_reference: true,
            surrogate_in_input_stream: true,
            unexpected_character_in_attribute_name: true,
            unexpected_character_in_unquoted_attribute_value: true,
            unexpected_equals_sign_before_attribute_name: true,
            unexpected_null_character: true,
            unexpected_question_mark_instead_of_tag_name: true,
            unexpected_solidus_in_tag: true,
            unknown_named_character_reference: true,
            x_invalid_end_tag: true,
            x_invalid_namespace: true,
        }
    }
}

/// A single template or style parse error in SFC byte coordinates.
pub struct HtmlParseError {
    pub message: &'static str,
    pub start: u32,
    pub end: u32,
}

/// Scan an SFC's `<template>` (if HTML) and `<style>` `v-bind(...)` blocks for parse errors.
pub fn scan_sfc_parse_errors(
    doc: &SfcDocument<'_>,
    options: &NoParsingErrorOptions,
    out: &mut Vec<HtmlParseError>,
) {
    if let Some(template) = &doc.template
        && template.lang.is_none_or(|lang| lang.eq_ignore_ascii_case("html"))
    {
        let mut scanner =
            TemplateErrorScanner::new(template.content, template.content_span.start, options, out);
        scanner.scan();
    }
    for style in &doc.styles {
        scan_style_v_bind_errors(style, out);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Html,
    Foreign,
}

struct OpenElement {
    tag_lower: String,
    namespace: Namespace,
    has_v_pre: bool,
}

struct TemplateErrorScanner<'a, 'out> {
    source: &'a str,
    bytes: &'a [u8],
    base: u32,
    options: &'a NoParsingErrorOptions,
    out: &'out mut Vec<HtmlParseError>,
    seen: FxHashSet<(u32, u32)>,
    stack: Vec<OpenElement>,
}

impl<'a, 'out> TemplateErrorScanner<'a, 'out> {
    fn new(
        source: &'a str,
        base: u32,
        options: &'a NoParsingErrorOptions,
        out: &'out mut Vec<HtmlParseError>,
    ) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            base,
            options,
            out,
            seen: FxHashSet::default(),
            stack: Vec::new(),
        }
    }

    fn in_v_pre(&self) -> bool {
        self.stack.iter().any(|el| el.has_v_pre)
    }

    fn emit(&mut self, rel_start: usize, rel_end: usize, message: &'static str) {
        let start = self.base + u32::try_from(rel_start).unwrap_or(0);
        let end = self.base + u32::try_from(rel_end).unwrap_or(0);
        if self.seen.insert((start, end)) {
            self.out.push(HtmlParseError { message, start, end });
        }
    }

    /// Emit an input-stream preprocessor error stepped back one UTF-8 scalar (matching `vue-eslint-parser`).
    fn emit_input_stream(&mut self, rel_start: usize, rel_end: usize, message: &'static str) {
        let back = self
            .source
            .get(..rel_start)
            .and_then(|prefix| prefix.chars().next_back())
            .map_or(0, char::len_utf8);
        let abs_start = self.base + u32::try_from(rel_start.saturating_sub(back)).unwrap_or(0);
        let abs_end = self.base + u32::try_from(rel_end).unwrap_or(0);
        if self.seen.insert((abs_start, abs_end)) {
            self.out.push(HtmlParseError { message, start: abs_start, end: abs_end });
        }
    }

    fn in_foreign_namespace(&self) -> bool {
        self.stack.last().is_some_and(|el| el.namespace == Namespace::Foreign)
    }

    fn scan(&mut self) {
        // 1. Input-stream character checks (`\0`, control chars, noncharacters).
        self.scan_input_stream_chars();

        // 2. Single-pass HTML/Vue template tokenizer.
        let mut i = 0usize;
        while i < self.bytes.len() {
            // Raw text / RCDATA element body (`<script>`, `<style>`, `<textarea>`, `<title>`).
            if let Some(raw_tag) = self
                .stack
                .last()
                .filter(|el| {
                    el.namespace == Namespace::Html && RAW_TEXT_TAGS.contains(el.tag_lower.as_str())
                })
                .map(|el| el.tag_lower.clone())
            {
                if let Some((end_tag_start, after_end)) =
                    find_raw_end_tag(self.bytes, i, raw_tag.as_bytes())
                {
                    // Check entities in RCDATA (`textarea`, `title`).
                    if matches!(raw_tag.as_str(), "textarea" | "title") {
                        self.scan_entities_in_slice(i, end_tag_start, false);
                    }
                    self.stack.pop();
                    i = after_end;
                    continue;
                }
                i = self.bytes.len();
                continue;
            }

            // Interpolation `{{ ... }}` (outside `v-pre`).
            if !self.in_v_pre() && self.bytes[i..].starts_with(b"{{") {
                if let Some(close_rel) = self.bytes[i + 2..].windows(2).position(|w| w == b"}}") {
                    let expr_start = i + 2;
                    let expr_end = expr_start + close_rel;
                    let expr = &self.source[expr_start..expr_end];
                    if let Some(err_rel) = expression_syntax_error_offset(expr, false) {
                        let pos = (expr_start + err_rel as usize).min(expr_end);
                        self.emit(pos, pos, "Error parsing JavaScript expression.");
                    }
                    i = expr_end + 2;
                    continue;
                }
                // Unclosed interpolation: advance past `{{`.
                i += 2;
                continue;
            }

            match self.bytes[i] {
                b'&' => {
                    i = self.scan_entity_at(i, false);
                }
                b'<' => {
                    i = self.scan_markup_at(i);
                }
                _ => {
                    i += 1;
                }
            }
        }
    }

    fn scan_input_stream_chars(&mut self) {
        for (idx, ch) in self.source.char_indices() {
            let end = idx + ch.len_utf8();
            if ch == '\0' {
                if self.options.unexpected_null_character {
                    self.emit(idx, end, "Parsing error: unexpected-null-character.");
                }
                continue;
            }
            let cp = ch as u32;
            let is_control = matches!(cp, 0x01..=0x1F | 0x7F..=0x9F)
                && !matches!(ch, '\t' | '\n' | '\u{0C}' | '\r');
            if is_control {
                if self.options.control_character_in_input_stream {
                    self.emit_input_stream(
                        idx,
                        end,
                        "Parsing error: control-character-in-input-stream.",
                    );
                }
                continue;
            }
            let is_nonchar = (0xFDD0..=0xFDEF).contains(&cp) || (cp & 0xFFFE) == 0xFFFE;
            if is_nonchar && self.options.noncharacter_in_input_stream {
                self.emit_input_stream(idx, end, "Parsing error: noncharacter-in-input-stream.");
            }
        }
    }

    fn scan_markup_at(&mut self, lt: usize) -> usize {
        let Some(&next) = self.bytes.get(lt + 1) else {
            if self.options.eof_before_tag_name {
                self.emit(
                    self.bytes.len(),
                    self.bytes.len(),
                    "Parsing error: eof-before-tag-name.",
                );
            }
            return self.bytes.len();
        };

        match next {
            b'!' => self.scan_markup_declaration(lt),
            b'?' => {
                if self.options.unexpected_question_mark_instead_of_tag_name {
                    self.emit(
                        lt + 1,
                        lt + 2,
                        "Parsing error: unexpected-question-mark-instead-of-tag-name.",
                    );
                }
                self.bytes[lt + 2..]
                    .iter()
                    .position(|&b| b == b'>')
                    .map_or(self.bytes.len(), |rel| lt + 2 + rel + 1)
            }
            b'/' => self.scan_end_tag(lt),
            b if b.is_ascii_alphabetic() => self.scan_start_tag(lt),
            _ => {
                if self.options.invalid_first_character_of_tag_name {
                    self.emit(
                        lt + 1,
                        lt + 1,
                        "Parsing error: invalid-first-character-of-tag-name.",
                    );
                }
                lt + 1
            }
        }
    }

    fn scan_markup_declaration(&mut self, lt: usize) -> usize {
        // Comment `<!--`
        if self.bytes[lt..].starts_with(b"<!--") {
            if self.bytes.get(lt + 4) == Some(&b'>') {
                if self.options.abrupt_closing_of_empty_comment {
                    self.emit(lt + 4, lt + 4, "Parsing error: abrupt-closing-of-empty-comment.");
                }
                return lt + 5;
            }
            if self.bytes.get(lt + 4..lt + 6) == Some(b"->") {
                if self.options.abrupt_closing_of_empty_comment {
                    self.emit(lt + 5, lt + 5, "Parsing error: abrupt-closing-of-empty-comment.");
                }
                return lt + 6;
            }
            let mut j = lt + 4;
            while j < self.bytes.len() {
                if self.bytes[j..].starts_with(b"-->") {
                    return j + 3;
                }
                if self.bytes[j..].starts_with(b"--!>") {
                    if self.options.incorrectly_closed_comment {
                        self.emit(j + 3, j + 3, "Parsing error: incorrectly-closed-comment.");
                    }
                    return j + 4;
                }
                if self.bytes[j..].starts_with(b"<!--") {
                    if self.options.nested_comment {
                        self.emit(j + 4, j + 4, "Parsing error: nested-comment.");
                    }
                    j += 4;
                    continue;
                }
                j += 1;
            }
            if self.options.eof_in_comment {
                self.emit(self.bytes.len(), self.bytes.len(), "Parsing error: eof-in-comment.");
            }
            return self.bytes.len();
        }

        // CDATA `<![CDATA[`
        if self.bytes[lt..].starts_with(b"<![CDATA[") {
            if !self.in_foreign_namespace() {
                if self.options.cdata_in_html_content {
                    self.emit(lt + 8, lt + 8, "Parsing error: cdata-in-html-content.");
                }
                return self.bytes[lt + 9..]
                    .windows(3)
                    .position(|w| w == b"]]>")
                    .map_or(self.bytes.len(), |rel| lt + 9 + rel + 3);
            }
            if let Some(end_rel) = self.bytes[lt + 9..].windows(3).position(|w| w == b"]]>") {
                return lt + 9 + end_rel + 3;
            }
            if self.options.eof_in_cdata {
                self.emit(self.bytes.len(), self.bytes.len(), "Parsing error: eof-in-cdata.");
            }
            return self.bytes.len();
        }

        // DOCTYPE (case-insensitive)
        if self.bytes.get(lt + 2..lt + 9).is_some_and(|s| s.eq_ignore_ascii_case(b"doctype")) {
            return self.bytes[lt + 9..]
                .iter()
                .position(|&b| b == b'>')
                .map_or(self.bytes.len(), |rel| lt + 9 + rel + 1);
        }

        // Bogus comment (`<!ELEMENT ...>`, `<!-foo>`)
        if self.options.incorrectly_opened_comment {
            self.emit(lt + 2, lt + 2, "Parsing error: incorrectly-opened-comment.");
        }
        self.bytes[lt + 2..]
            .iter()
            .position(|&b| b == b'>')
            .map_or(self.bytes.len(), |rel| lt + 2 + rel + 1)
    }

    fn scan_end_tag(&mut self, lt: usize) -> usize {
        let Some(&first) = self.bytes.get(lt + 2) else {
            if self.options.eof_before_tag_name {
                self.emit(
                    self.bytes.len(),
                    self.bytes.len(),
                    "Parsing error: eof-before-tag-name.",
                );
            }
            return self.bytes.len();
        };
        if first == b'>' {
            if self.options.missing_end_tag_name {
                self.emit(lt + 2, lt + 3, "Parsing error: missing-end-tag-name.");
            }
            return lt + 3;
        }
        if !first.is_ascii_alphabetic() {
            if self.options.invalid_first_character_of_tag_name {
                self.emit(lt + 2, lt + 2, "Parsing error: invalid-first-character-of-tag-name.");
            }
            return self.bytes[lt + 2..]
                .iter()
                .position(|&b| b == b'>')
                .map_or(self.bytes.len(), |rel| lt + 2 + rel + 1);
        }

        let name_start = lt + 2;
        let mut i = name_start;
        while i < self.bytes.len()
            && !self.bytes[i].is_ascii_whitespace()
            && !matches!(self.bytes[i], b'/' | b'>')
        {
            i += 1;
        }
        let tag_raw = &self.source[name_start..i];
        let tag_lower = tag_raw.cow_to_ascii_lowercase();

        let mut reported_attrs = false;
        let mut quote: Option<u8> = None;

        while i < self.bytes.len() {
            let b = self.bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'>' => {
                    self.close_element(&tag_lower, lt, i + 1);
                    return i + 1;
                }
                b if b.is_ascii_whitespace() => {
                    i += 1;
                }
                b'/' if self.bytes.get(i + 1) == Some(&b'>') => {
                    if self.options.end_tag_with_trailing_solidus {
                        self.emit(i, i + 1, "Parsing error: end-tag-with-trailing-solidus.");
                    }
                    self.close_element(&tag_lower, lt, i + 2);
                    return i + 2;
                }
                b'\'' | b'"' => {
                    quote = Some(b);
                    i += 1;
                }
                _ => {
                    let char_len =
                        self.source.get(i..).and_then(|s| s.chars().next()).map_or(1, char::len_utf8);
                    if !reported_attrs && self.options.end_tag_with_attributes {
                        reported_attrs = true;
                        self.emit(i, i + char_len, "Parsing error: end-tag-with-attributes.");
                    }
                    i += char_len;
                }
            }
        }

        if self.options.eof_in_tag {
            self.emit(self.bytes.len(), self.bytes.len(), "Parsing error: eof-in-tag.");
        }
        self.bytes.len()
    }

    fn close_element(&mut self, tag_lower: &str, lt: usize, end: usize) {
        if let Some(pos) = self.stack.iter().rposition(|el| el.tag_lower == tag_lower) {
            self.stack.truncate(pos);
        } else if self.options.x_invalid_end_tag {
            self.emit(lt, end, "Parsing error: x-invalid-end-tag.");
        }
    }

    fn scan_start_tag(&mut self, lt: usize) -> usize {
        let name_start = lt + 1;
        let mut i = name_start;
        while i < self.bytes.len()
            && !self.bytes[i].is_ascii_whitespace()
            && !matches!(self.bytes[i], b'/' | b'>')
        {
            i += 1;
        }
        let tag_raw = &self.source[name_start..i];
        let tag_lower = tag_raw.cow_to_ascii_lowercase().into_owned();

        let mut seen_attrs: FxHashSet<String> = FxHashSet::default();
        let mut has_v_pre = false;
        let mut self_closing = false;
        let mut namespace =
            if self.in_foreign_namespace() || matches!(tag_lower.as_str(), "svg" | "math") {
                Namespace::Foreign
            } else {
                Namespace::Html
            };
        let mut invalid_attr_name_in_this_tag = false;
        let mut closed = false;

        while i < self.bytes.len() {
            // Skip whitespace before attribute.
            let ws_start = i;
            while i < self.bytes.len() && self.bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let had_ws = i > ws_start;

            let Some(&b) = self.bytes.get(i) else {
                break;
            };
            if b == b'>' {
                i += 1;
                closed = true;
                break;
            }
            if b == b'/' {
                if self.bytes.get(i + 1) == Some(&b'>') {
                    self_closing = true;
                    i += 2;
                    closed = true;
                    break;
                }
                if self.options.unexpected_solidus_in_tag {
                    self.emit(i + 1, i + 1, "Parsing error: unexpected-solidus-in-tag.");
                }
                i += 1;
                continue;
            }

            if !had_ws
                && !seen_attrs.is_empty()
                && !invalid_attr_name_in_this_tag
                && self.options.missing_whitespace_between_attributes
            {
                self.emit(i, i, "Parsing error: missing-whitespace-between-attributes.");
            }

            // Attribute name.
            if b == b'=' {
                if self.options.unexpected_equals_sign_before_attribute_name {
                    self.emit(
                        i,
                        i + 1,
                        "Parsing error: unexpected-equals-sign-before-attribute-name.",
                    );
                }
                i += 1;
            }

            let attr_name_start = i;
            let mut bracket_depth = 0usize;
            while i < self.bytes.len() {
                let ch = self.bytes[i];
                if ch == b'[' {
                    bracket_depth += 1;
                } else if ch == b']' {
                    bracket_depth = bracket_depth.saturating_sub(1);
                } else if bracket_depth == 0
                    && (ch.is_ascii_whitespace() || matches!(ch, b'=' | b'/' | b'>'))
                {
                    break;
                } else if bracket_depth == 0 && matches!(ch, b'"' | b'\'' | b'<') {
                    invalid_attr_name_in_this_tag = true;
                    if self.options.unexpected_character_in_attribute_name {
                        self.emit(
                            i,
                            i + 1,
                            "Parsing error: unexpected-character-in-attribute-name.",
                        );
                    }
                }
                i += 1;
            }
            let attr_name_end = i;
            let attr_name = &self.source[attr_name_start..attr_name_end];
            if attr_name == "v-pre" {
                has_v_pre = true;
            }
            if !attr_name.is_empty() {
                let attr_lower = attr_name.cow_to_ascii_lowercase().into_owned();
                if !seen_attrs.insert(attr_lower) && self.options.duplicate_attribute {
                    self.emit(
                        attr_name_start,
                        attr_name_end,
                        "Parsing error: duplicate-attribute.",
                    );
                }
            }

            // Optional `= value`. Look ahead without advancing `i` unless `=`
            // follows, so separator whitespace after a valueless attribute
            // (e.g. `novalidate @submit="…"`) stays visible to the next attribute.
            let mut eq_pos = i;
            while eq_pos < self.bytes.len() && self.bytes[eq_pos].is_ascii_whitespace() {
                eq_pos += 1;
            }
            let mut attr_val: Option<(usize, usize)> = None;
            if self.bytes.get(eq_pos) == Some(&b'=') {
                i = eq_pos + 1;
                while i < self.bytes.len() && self.bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                match self.bytes.get(i).copied() {
                    None => {
                        break;
                    }
                    Some(b'>') => {
                        if self.options.missing_attribute_value {
                            self.emit(i, i + 1, "Parsing error: missing-attribute-value.");
                        }
                        i += 1;
                        closed = true;
                        break;
                    }
                    Some(q @ (b'"' | b'\'')) => {
                        let val_start = i + 1;
                        i += 1;
                        while i < self.bytes.len() && self.bytes[i] != q {
                            i += 1;
                        }
                        if i >= self.bytes.len() {
                            break;
                        }
                        let val_end = i;
                        i += 1;
                        attr_val = Some((val_start, val_end));
                    }
                    Some(_) => {
                        let val_start = i;
                        while i < self.bytes.len()
                            && !self.bytes[i].is_ascii_whitespace()
                            && self.bytes[i] != b'>'
                        {
                            if matches!(self.bytes[i], b'"' | b'\'' | b'<' | b'=' | b'`')
                                && self.options.unexpected_character_in_unquoted_attribute_value
                            {
                                self.emit(
                                    i,
                                    i + 1,
                                    "Parsing error: unexpected-character-in-unquoted-attribute-value.",
                                );
                            }
                            i += 1;
                        }
                        attr_val = Some((val_start, i));
                    }
                }
            }

            // Validate `xmlns`, directive expressions, or plain-attribute entities.
            if let Some((val_start, val_end)) = attr_val {
                let val_str = &self.source[val_start..val_end];
                if attr_name == "xmlns" {
                    if matches!(val_str, HTML_NAMESPACE | SVG_NAMESPACE | MATHML_NAMESPACE) {
                        if val_str != HTML_NAMESPACE {
                            namespace = Namespace::Foreign;
                        }
                    } else if self.options.x_invalid_namespace {
                        self.emit(
                            attr_name_start,
                            attr_name_end,
                            "Parsing error: x-invalid-namespace.",
                        );
                    }
                } else if !self.in_v_pre() && !has_v_pre && is_vue_directive_attr(attr_name) {
                    self.validate_directive_value(attr_name, val_start, val_end);
                } else {
                    self.scan_entities_in_slice(val_start, val_end, true);
                }
            }
        }

        if !closed {
            if self.options.eof_in_tag {
                self.emit(self.bytes.len(), self.bytes.len(), "Parsing error: eof-in-tag.");
            }
            return self.bytes.len();
        }

        if self_closing {
            if namespace == Namespace::Html
                && is_html_tag(tag_raw)
                && !is_void_tag(tag_raw)
                && self.options.non_void_html_element_start_tag_with_trailing_solidus
            {
                self.emit(
                    lt,
                    i,
                    "Parsing error: non-void-html-element-start-tag-with-trailing-solidus.",
                );
            }
        } else if !(namespace == Namespace::Html && is_void_tag(&tag_lower)) {
            self.stack.push(OpenElement { tag_lower, namespace, has_v_pre });
        }

        i
    }

    fn validate_directive_value(&mut self, attr_name: &str, val_start: usize, val_end: usize) {
        let content = &self.source[val_start..val_end];
        if content.is_empty() {
            return;
        }
        if attr_name == "v-for" {
            if let Some(err_rel) = v_for_syntax_error_offset(content) {
                let pos = (val_start + err_rel as usize).min(val_end);
                self.emit(pos, pos, "Error parsing JavaScript expression.");
            }
            return;
        }
        let dir_base = attr_name.split([':', '.']).next().unwrap_or(attr_name);
        if matches!(dir_base, "v-else" | "v-pre" | "v-cloak" | "v-once" | "v-slot")
            || attr_name.starts_with('#')
        {
            return;
        }
        if content.trim().is_empty() {
            self.emit(val_start, val_end, "Error parsing JavaScript expression.");
            return;
        }
        let is_event = attr_name.starts_with('@') || dir_base == "v-on";
        if let Some(err_rel) = expression_syntax_error_offset(content, is_event) {
            let pos = (val_start + err_rel as usize).min(val_end);
            self.emit(pos, pos, "Error parsing JavaScript expression.");
        }
    }

    fn scan_entities_in_slice(&mut self, start: usize, end: usize, in_attr: bool) {
        let mut i = start;
        while i < end {
            if self.bytes[i] == b'&' {
                i = self.scan_entity_at(i, in_attr);
            } else {
                i += 1;
            }
        }
    }

    fn scan_entity_at(&mut self, amp: usize, in_attr: bool) -> usize {
        let rest = &self.bytes[amp..];
        if rest.get(1) == Some(&b'#') {
            return self.scan_numeric_entity(amp);
        }
        let name_len = rest
            .get(1..)
            .unwrap_or_default()
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len == 0 {
            return amp + 1;
        }
        let name = &self.source[amp + 1..amp + 1 + name_len];
        let has_semi = rest.get(1 + name_len) == Some(&b';');
        if has_semi {
            let end = amp + 1 + name_len + 1;
            if !is_known_named_entity(name) && self.options.unknown_named_character_reference {
                self.emit(end - 1, end, "Parsing error: unknown-named-character-reference.");
            }
            return end;
        }
        // Without semicolon: check legacy HTML5 entity prefixes (longest match).
        if is_legacy_entity_without_semicolon(name) {
            let next_after = rest.get(1 + name_len).copied();
            let suppress_in_attr =
                in_attr && next_after.is_some_and(|b| b == b'=' || b.is_ascii_alphanumeric());
            if !suppress_in_attr && self.options.missing_semicolon_after_character_reference {
                let end = amp + 1 + name_len;
                self.emit(
                    end - 1,
                    end,
                    "Parsing error: missing-semicolon-after-character-reference.",
                );
            }
            return amp + 1 + name_len;
        }
        amp + 1 + name_len
    }

    fn scan_numeric_entity(&mut self, amp: usize) -> usize {
        let rest = &self.bytes[amp..];
        let (digits_start, radix) = match rest.get(2) {
            Some(b'x' | b'X') => (3usize, 16u32),
            _ => (2usize, 10u32),
        };
        let digits = rest
            .get(digits_start..)
            .unwrap_or_default()
            .iter()
            .take_while(|&&b| char::from(b).is_digit(radix))
            .count();
        if digits == 0 {
            let end = amp + digits_start;
            if self.options.absence_of_digits_in_numeric_character_reference {
                self.emit(
                    end,
                    end,
                    "Parsing error: absence-of-digits-in-numeric-character-reference.",
                );
            }
            return end;
        }
        let digits_end = digits_start + digits;
        let value = rest[digits_start..digits_end]
            .iter()
            .filter_map(|&b| char::from(b).to_digit(radix))
            .fold(0u32, |acc, d| acc.saturating_mul(radix).saturating_add(d).min(0x11_0000));
        let terminated = rest.get(digits_end) == Some(&b';');
        let end = amp + digits_end + usize::from(terminated);

        if !terminated && self.options.missing_semicolon_after_character_reference {
            self.emit(end, end, "Parsing error: missing-semicolon-after-character-reference.");
        }
        match value {
            0 => {
                if self.options.null_character_reference {
                    self.emit(end, end, "Parsing error: null-character-reference.");
                }
            }
            0x11_0000.. => {
                if self.options.character_reference_outside_unicode_range {
                    self.emit(
                        end,
                        end,
                        "Parsing error: character-reference-outside-unicode-range.",
                    );
                }
            }
            0xD800..=0xDFFF => {
                if self.options.surrogate_character_reference {
                    self.emit(end, end, "Parsing error: surrogate-character-reference.");
                }
            }
            v if ((0xFDD0..=0xFDEF).contains(&v) || (v & 0xFFFE == 0xFFFE))
                && self.options.noncharacter_character_reference =>
            {
                self.emit(end, end, "Parsing error: noncharacter-character-reference.");
            }
            0x0D | 0x01..=0x08 | 0x0B | 0x0E..=0x1F | 0x7F..=0x9F
                if self.options.control_character_reference =>
            {
                self.emit(end, end, "Parsing error: control-character-reference.");
            }
            _ => {}
        }
        end
    }
}

fn is_vue_directive_attr(attr_name: &str) -> bool {
    attr_name.starts_with(':')
        || attr_name.starts_with('@')
        || attr_name.starts_with('.')
        || attr_name.starts_with('#')
        || attr_name.starts_with("v-")
}

fn find_raw_end_tag(bytes: &[u8], mut i: usize, tag_lower: &[u8]) -> Option<(usize, usize)> {
    while i + 2 + tag_lower.len() < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes
                .get(i + 2..i + 2 + tag_lower.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(tag_lower))
        {
            let after = i + 2 + tag_lower.len();
            if let Some(gt_rel) = bytes[after..].iter().position(|&b| b == b'>')
                && bytes[after..after + gt_rel].iter().all(u8::is_ascii_whitespace)
            {
                return Some((i, after + gt_rel + 1));
            }
        }
        i += 1;
    }
    None
}

fn scan_style_v_bind_errors(style: &StyleBlock<'_>, out: &mut Vec<HtmlParseError>) {
    let css = style.content;
    let base = style.content_span.start;
    for (_, _, raw_slice) in crate::sfc::iter_style_v_bind_expressions(style) {
        let raw = raw_slice.trim();
        let inner = raw
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .or_else(|| raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
            .unwrap_or(raw);
        if !inner.is_empty()
            && let Some(err_rel) = expression_syntax_error_offset(inner, false)
        {
            let inner_offset = (inner.as_ptr() as usize).saturating_sub(css.as_ptr() as usize);
            let pos = base
                + u32::try_from(inner_offset).unwrap_or(0)
                + err_rel.min(u32::try_from(inner.len()).unwrap_or(0));
            out.push(HtmlParseError {
                message: "Error parsing JavaScript expression.",
                start: pos,
                end: pos,
            });
        }
    }
}
