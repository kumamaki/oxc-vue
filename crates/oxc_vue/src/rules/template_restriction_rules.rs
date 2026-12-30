//! Template restriction, whitespace, i18n, and component-casing rules:
//! - `vue/no-restricted-class`
//! - `vue/no-restricted-html-elements`
//! - `vue/no-restricted-static-attribute`
//! - `vue/no-restricted-v-bind`
//! - `vue/no-restricted-v-on`
//! - `vue/no-static-inline-styles`
//! - `vue/no-bare-strings-in-template`
//! - `vue/no-irregular-whitespace`
//! - `vue/component-name-in-template-casing`

use lazy_regex::regex::Regex;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BinaryOperator, CallExpression, ExportDefaultDeclarationKind, Expression,
    ImportDeclarationSpecifier, ObjectExpression, ObjectPropertyKind, PropertyKey, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, NodeId, NodeKind, Quote, Root},
};
use oxc_parser::Source;
use oxc_span::SourceType;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    casing::{is_kebab_case, is_pascal_case, kebab_case, pascal_case},
    expr::{parse_expression, script_source_type, unwrap_parens},
    regex_match::PatternMatcher,
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
    tags::is_platform_tag,
};

pub const RULE_NO_RESTRICTED_CLASS: &str = "vue/no-restricted-class";
pub const RULE_NO_RESTRICTED_HTML_ELEMENTS: &str = "vue/no-restricted-html-elements";
pub const RULE_NO_RESTRICTED_STATIC_ATTRIBUTE: &str = "vue/no-restricted-static-attribute";
pub const RULE_NO_RESTRICTED_V_BIND: &str = "vue/no-restricted-v-bind";
pub const RULE_NO_RESTRICTED_V_ON: &str = "vue/no-restricted-v-on";
pub const RULE_NO_STATIC_INLINE_STYLES: &str = "vue/no-static-inline-styles";
pub const RULE_NO_BARE_STRINGS_IN_TEMPLATE: &str = "vue/no-bare-strings-in-template";
pub const RULE_NO_IRREGULAR_WHITESPACE: &str = "vue/no-irregular-whitespace";
pub const RULE_COMPONENT_NAME_IN_TEMPLATE_CASING: &str = "vue/component-name-in-template-casing";

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedClassOptions {
    pub matcher: PatternMatcher,
}

impl NoRestrictedClassOptions {
    /// Parse ESLint variadic string options `[string, ...]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let mut patterns = Vec::with_capacity(raw.len());
        for item in raw {
            let Some(s) = item.as_str() else {
                return Err("Expected string items for vue/no-restricted-class.".to_string());
            };
            patterns.push(s.to_string());
        }
        Ok(Self { matcher: PatternMatcher::compile(&patterns)? })
    }
}

#[derive(Debug, Clone)]
pub struct RestrictedHtmlElementEntry {
    pub elements: Vec<String>,
    pub message: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedHtmlElementsOptions {
    pub entries: Vec<RestrictedHtmlElementEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedHtmlObj {
    element: StringOrVec,
    message: Option<String>,
}

impl NoRestrictedHtmlElementsOptions {
    /// Parse ESLint variadic options `[string | { element, message? }, ...]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if let Some(s) = item.as_str() {
                entries.push(RestrictedHtmlElementEntry {
                    elements: vec![s.to_string()],
                    message: None,
                });
            } else {
                let obj: RawRestrictedHtmlObj =
                    serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
                if obj.message.as_deref() == Some("") {
                    return Err("`message` must not be empty.".to_string());
                }
                let elements = match obj.element {
                    StringOrVec::One(s) => vec![s],
                    StringOrVec::Many(v) => v,
                };
                entries.push(RestrictedHtmlElementEntry { elements, message: obj.message });
            }
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone)]
pub enum RestrictedAttrValue {
    TrueBool,
    Pattern(PatternMatcher),
}

#[derive(Debug, Clone)]
pub struct RestrictedStaticAttrEntry {
    pub key: PatternMatcher,
    pub value: Option<RestrictedAttrValue>,
    pub element: Option<PatternMatcher>,
    pub message: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedStaticAttributeOptions {
    pub entries: Vec<RestrictedStaticAttrEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedStaticAttrObj {
    key: String,
    value: Option<Value>,
    element: Option<String>,
    message: Option<String>,
}

impl NoRestrictedStaticAttributeOptions {
    /// Parse ESLint variadic options `[string | { key, value?, element?, message? }, ...]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if let Some(s) = item.as_str() {
                entries.push(RestrictedStaticAttrEntry {
                    key: PatternMatcher::compile(&[s.to_string()])?,
                    value: None,
                    element: None,
                    message: None,
                });
            } else {
                let obj: RawRestrictedStaticAttrObj =
                    serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
                if obj.message.as_deref() == Some("") {
                    return Err("`message` must not be empty.".to_string());
                }
                let value = match obj.value {
                    None => None,
                    Some(Value::Bool(true)) => Some(RestrictedAttrValue::TrueBool),
                    Some(Value::String(s)) => {
                        Some(RestrictedAttrValue::Pattern(PatternMatcher::compile(&[s])?))
                    }
                    Some(_) => {
                        return Err("`value` must be a string or `true`.".to_string());
                    }
                };
                let element = obj
                    .element
                    .map(|e| PatternMatcher::compile(&[e]))
                    .transpose()?;
                entries.push(RestrictedStaticAttrEntry {
                    key: PatternMatcher::compile(&[obj.key])?,
                    value,
                    element,
                    message: obj.message,
                });
            }
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Clone)]
pub struct RestrictedDirectiveEntry {
    /// `None` means `argument === null` (object-spread `v-bind="obj"` / `v-on="handlers"`).
    pub argument: Option<PatternMatcher>,
    pub modifiers: Vec<String>,
    pub element: Option<PatternMatcher>,
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NoRestrictedVBindOptions {
    pub entries: Vec<RestrictedDirectiveEntry>,
}

impl Default for NoRestrictedVBindOptions {
    fn default() -> Self {
        Self {
            entries: vec![RestrictedDirectiveEntry {
                argument: Some(
                    PatternMatcher::compile(&["/^v-/".to_string()])
                        .expect("default regex is valid"),
                ),
                modifiers: Vec::new(),
                element: None,
                message: Some(
                    "Using `:v-xxx` is not allowed. Instead, remove `:` and use it as directive."
                        .to_string(),
                ),
            }],
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedVOnOptions {
    pub entries: Vec<RestrictedDirectiveEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedDirectiveObj {
    argument: Option<String>,
    modifiers: Option<Vec<String>>,
    element: Option<String>,
    message: Option<String>,
}

impl NoRestrictedVBindOptions {
    /// Parse ESLint variadic options for `vue/no-restricted-v-bind`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        let entries = parse_restricted_directive_options(
            raw,
            &["prop", "camel", "sync", "attr"],
            false,
        )?;
        Ok(Self { entries })
    }
}

impl NoRestrictedVOnOptions {
    /// Parse ESLint variadic options for `vue/no-restricted-v-on`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        let entries = parse_restricted_directive_options(
            raw,
            &["prevent", "stop", "capture", "self", "once", "passive"],
            true,
        )?;
        Ok(Self { entries })
    }
}

fn parse_restricted_directive_options(
    raw: &[Value],
    allowed_modifiers: &[&str],
    require_non_empty_modifiers: bool,
) -> Result<Vec<RestrictedDirectiveEntry>, String> {
    let mut entries = Vec::with_capacity(raw.len());
    for item in raw {
        match item {
            Value::Null => entries.push(RestrictedDirectiveEntry {
                argument: None,
                modifiers: Vec::new(),
                element: None,
                message: None,
            }),
            Value::String(s) => entries.push(RestrictedDirectiveEntry {
                argument: Some(PatternMatcher::compile(std::slice::from_ref(s))?),
                modifiers: Vec::new(),
                element: None,
                message: None,
            }),
            Value::Object(map) => {
                if !map.contains_key("argument") {
                    return Err("Missing required `argument` field.".to_string());
                }
                let obj: RawRestrictedDirectiveObj =
                    serde_json::from_value(item.clone()).map_err(|error| error.to_string())?;
                if obj.message.as_deref() == Some("") {
                    return Err("`message` must not be empty.".to_string());
                }
                let modifiers = obj.modifiers.unwrap_or_default();
                if require_non_empty_modifiers
                    && map.contains_key("modifiers")
                    && modifiers.is_empty()
                {
                    return Err("`modifiers` must contain at least one item.".to_string());
                }
                for m in &modifiers {
                    if !allowed_modifiers.contains(&m.as_str()) {
                        return Err(format!("Unknown modifier '{m}'."));
                    }
                }
                let argument = obj
                    .argument
                    .map(|a| PatternMatcher::compile(&[a]))
                    .transpose()?;
                let element = obj
                    .element
                    .map(|e| PatternMatcher::compile(&[e]))
                    .transpose()?;
                entries.push(RestrictedDirectiveEntry {
                    argument,
                    modifiers,
                    element,
                    message: obj.message,
                });
            }
            _ => return Err("Expected string, null, or option object.".to_string()),
        }
    }
    Ok(entries)
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoStaticInlineStylesOptions {
    pub allow_binding: bool,
}

impl NoStaticInlineStylesOptions {
    /// Parse ESLint options `[{ allowBinding?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/no-bare-strings-in-template`
// ---------------------------------------------------------------------------

const DEFAULT_BARE_ALLOWLIST: &[&str] = &[
    "(", ")", ",", ".", "&", "+", "-", "=", "*", "/", "#", "%", "!", "?", ":", "[", "]", "{", "}",
    "<", ">", "\u{00B7}", "\u{2022}", "\u{2010}", "\u{2013}", "\u{2014}", "\u{2212}", "|",
];

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawBareStringsOptions {
    allowlist: Option<Vec<String>>,
    attributes: Option<FxHashMap<String, Vec<String>>>,
    directives: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct NoBareStringsOptions {
    pub string_allowlist_re: Option<Regex>,
    pub regex_allowlist: Vec<Regex>,
    pub attr_names: FxHashMap<String, FxHashSet<String>>,
    pub attr_regexes: Vec<(Regex, FxHashSet<String>)>,
    pub directives: Vec<String>,
}

impl Default for NoBareStringsOptions {
    fn default() -> Self {
        let allowlist: Vec<String> =
            DEFAULT_BARE_ALLOWLIST.iter().map(|s| (*s).to_string()).collect();
        let mut attr_map = FxHashMap::default();
        attr_map.insert(
            "/.+/".to_string(),
            ["title", "aria-label", "aria-placeholder", "aria-roledescription", "aria-valuetext"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        );
        attr_map.insert("input".to_string(), vec!["placeholder".to_string()]);
        attr_map.insert("img".to_string(), vec!["alt".to_string()]);
        Self::build(&allowlist, &attr_map, vec!["v-text".to_string()])
            .expect("default bare strings options are valid")
    }
}

impl NoBareStringsOptions {
    /// Parse ESLint options `[{ allowlist?, attributes?, directives? }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation or regex compilation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawBareStringsOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let allowlist = parsed.allowlist.unwrap_or_else(|| {
            DEFAULT_BARE_ALLOWLIST.iter().map(|s| (*s).to_string()).collect()
        });
        let attributes = parsed.attributes.unwrap_or_else(|| {
            let mut m = FxHashMap::default();
            m.insert(
                "/.+/".to_string(),
                [
                    "title",
                    "aria-label",
                    "aria-placeholder",
                    "aria-roledescription",
                    "aria-valuetext",
                ]
                .into_iter()
                .map(str::to_string)
                .collect(),
            );
            m.insert("input".to_string(), vec!["placeholder".to_string()]);
            m.insert("img".to_string(), vec!["alt".to_string()]);
            m
        });
        let directives = parsed.directives.unwrap_or_else(|| vec!["v-text".to_string()]);
        for dir in &directives {
            if !dir.starts_with("v-") {
                return Err(format!("Directive '{dir}' must start with 'v-'."));
            }
        }
        Self::build(&allowlist, &attributes, directives)
    }

    fn build(
        allowlist: &[String],
        attributes: &FxHashMap<String, Vec<String>>,
        directives: Vec<String>,
    ) -> Result<Self, String> {
        let mut plain_words: Vec<String> = Vec::new();
        let mut regex_allowlist = Vec::new();
        for item in allowlist {
            if let Some(re) = parse_js_regex_literal(item)? {
                regex_allowlist.push(re);
            } else if !item.is_empty() {
                plain_words.push(item.clone());
            }
        }
        plain_words.sort_by_key(|a| std::cmp::Reverse(a.len()));
        let string_allowlist_re = if plain_words.is_empty() {
            None
        } else {
            let joined = plain_words
                .iter()
                .map(|w| lazy_regex::regex::escape(w))
                .collect::<Vec<_>>()
                .join("|");
            Some(Regex::new(&joined).map_err(|error| error.to_string())?)
        };

        let mut attr_names = FxHashMap::default();
        let mut attr_regexes = Vec::new();
        for (tag, attrs) in attributes {
            let set: FxHashSet<String> = attrs.iter().cloned().collect();
            if let Some(re) = parse_js_regex_literal(tag)? {
                attr_regexes.push((re, set));
            } else {
                attr_names.insert(tag.clone(), set);
            }
        }

        Ok(Self { string_allowlist_re, regex_allowlist, attr_names, attr_regexes, directives })
    }

    fn has_bare_string(&self, input: &str) -> bool {
        let mut result = input.trim().to_string();
        if let Some(re) = &self.string_allowlist_re {
            result = re.replace_all(&result, "").into_owned();
        }
        for re in &self.regex_allowlist {
            result = re.replace_all(&result, "").into_owned();
        }
        !result.trim().is_empty()
    }

    fn target_attrs_for_tag(&self, tag_name: &str) -> FxHashSet<String> {
        let mut out = FxHashSet::default();
        self.collect_target_attrs(tag_name, &mut out);
        if is_kebab_case(tag_name) {
            self.collect_target_attrs(&pascal_case(tag_name), &mut out);
        }
        out
    }

    fn collect_target_attrs(&self, tag_name: &str, out: &mut FxHashSet<String>) {
        if let Some(set) = self.attr_names.get(tag_name) {
            out.extend(set.iter().cloned());
        }
        for (re, set) in &self.attr_regexes {
            if re.is_match(tag_name) {
                out.extend(set.iter().cloned());
            }
        }
    }
}

fn parse_js_regex_literal(s: &str) -> Result<Option<Regex>, String> {
    if !s.starts_with('/') || s.len() < 2 {
        return Ok(None);
    }
    let Some(last_slash) = s[1..].rfind('/') else {
        return Ok(None);
    };
    let last_slash = last_slash + 1;
    let flags = &s[last_slash + 1..];
    if !flags.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Ok(None);
    }
    let body = &s[1..last_slash];
    let mut prefix = String::new();
    if flags.contains('i') {
        prefix.push_str("(?i)");
    }
    if flags.contains('m') {
        prefix.push_str("(?m)");
    }
    if flags.contains('s') {
        prefix.push_str("(?s)");
    }
    let compiled = Regex::new(&format!("{prefix}{body}")).map_err(|error| error.to_string())?;
    Ok(Some(compiled))
}

// ---------------------------------------------------------------------------
// Options: `vue/no-irregular-whitespace`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(clippy::struct_excessive_bools, reason = "matches ESLint schema option flags")]
pub struct NoIrregularWhitespaceOptions {
    #[serde(rename = "skipComments")]
    pub skip_comments: bool,
    #[serde(rename = "skipStrings")]
    pub skip_strings: bool,
    #[serde(rename = "skipTemplates")]
    pub skip_templates: bool,
    #[serde(rename = "skipRegExps")]
    pub skip_reg_exps: bool,
    #[serde(rename = "skipHTMLAttributeValues")]
    pub skip_html_attribute_values: bool,
    #[serde(rename = "skipHTMLTextContents")]
    pub skip_html_text_contents: bool,
}

impl Default for NoIrregularWhitespaceOptions {
    fn default() -> Self {
        Self {
            skip_comments: false,
            skip_strings: true,
            skip_templates: false,
            skip_reg_exps: false,
            skip_html_attribute_values: false,
            skip_html_text_contents: false,
        }
    }
}

impl NoIrregularWhitespaceOptions {
    /// Parse ESLint options for `vue/no-irregular-whitespace`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

// ---------------------------------------------------------------------------
// Options: `vue/component-name-in-template-casing`
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ComponentTemplateCasing {
    #[default]
    #[serde(rename = "PascalCase")]
    PascalCase,
    #[serde(rename = "kebab-case")]
    KebabCase,
}

impl ComponentTemplateCasing {
    const fn as_str(self) -> &'static str {
        match self {
            Self::PascalCase => "PascalCase",
            Self::KebabCase => "kebab-case",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawComponentCasingSecond {
    globals: Vec<String>,
    ignores: Vec<String>,
    registered_components_only: bool,
}

impl Default for RawComponentCasingSecond {
    fn default() -> Self {
        Self { globals: Vec::new(), ignores: Vec::new(), registered_components_only: true }
    }
}

#[derive(Debug, Clone)]
pub struct ComponentNameInTemplateCasingOptions {
    pub casing: ComponentTemplateCasing,
    pub global_names: FxHashSet<String>,
    pub global_patterns: PatternMatcher,
    pub ignores: PatternMatcher,
    pub registered_components_only: bool,
}

impl Default for ComponentNameInTemplateCasingOptions {
    fn default() -> Self {
        Self {
            casing: ComponentTemplateCasing::PascalCase,
            global_names: FxHashSet::default(),
            global_patterns: PatternMatcher::default(),
            ignores: PatternMatcher::default(),
            registered_components_only: true,
        }
    }
}

impl ComponentNameInTemplateCasingOptions {
    /// Parse ESLint options `["PascalCase" | "kebab-case", { globals?, ignores?, registeredComponentsOnly? }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let (casing, second) = match raw {
            [] => return Ok(Self::default()),
            [first] => (
                serde_json::from_value::<ComponentTemplateCasing>(first.clone())
                    .map_err(|error| error.to_string())?,
                RawComponentCasingSecond::default(),
            ),
            [first, sec] => (
                serde_json::from_value::<ComponentTemplateCasing>(first.clone())
                    .map_err(|error| error.to_string())?,
                serde_json::from_value::<RawComponentCasingSecond>(sec.clone())
                    .map_err(|error| error.to_string())?,
            ),
            _ => return Err(format!("Expected at most 2 options, received {}.", raw.len())),
        };

        let mut global_names = FxHashSet::default();
        let mut global_regex_raw = Vec::new();
        for g in second.globals {
            if parse_js_regex_literal(&g)?.is_some() {
                global_regex_raw.push(g);
            } else {
                global_names.insert(pascal_case(&g));
            }
        }
        Ok(Self {
            casing,
            global_names,
            global_patterns: PatternMatcher::compile(&global_regex_raw)?,
            ignores: PatternMatcher::compile(&second.ignores)?,
            registered_components_only: second.registered_components_only,
        })
    }
}

// ---------------------------------------------------------------------------
// Config & Entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct TemplateRestrictionConfig {
    pub no_restricted_class: Option<NoRestrictedClassOptions>,
    pub no_restricted_html_elements: Option<NoRestrictedHtmlElementsOptions>,
    pub no_restricted_static_attribute: Option<NoRestrictedStaticAttributeOptions>,
    pub no_restricted_v_bind: Option<NoRestrictedVBindOptions>,
    pub no_restricted_v_on: Option<NoRestrictedVOnOptions>,
    pub no_static_inline_styles: Option<NoStaticInlineStylesOptions>,
    pub no_bare_strings_in_template: Option<NoBareStringsOptions>,
    pub no_irregular_whitespace: Option<NoIrregularWhitespaceOptions>,
    pub component_name_in_template_casing: Option<ComponentNameInTemplateCasingOptions>,
}

impl TemplateRestrictionConfig {
    pub const fn any_enabled(&self) -> bool {
        self.no_restricted_class.is_some()
            || self.no_restricted_html_elements.is_some()
            || self.no_restricted_static_attribute.is_some()
            || self.no_restricted_v_bind.is_some()
            || self.no_restricted_v_on.is_some()
            || self.no_static_inline_styles.is_some()
            || self.no_bare_strings_in_template.is_some()
            || self.no_irregular_whitespace.is_some()
            || self.component_name_in_template_casing.is_some()
    }
}

pub fn check_sfc(doc: &SfcDocument<'_>, config: &TemplateRestrictionConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
        return;
    }
    if let Some(opts) = config.no_irregular_whitespace {
        check_no_irregular_whitespace_sfc(doc, opts, out);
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

    let registered_components = config
        .component_name_in_template_casing
        .as_ref()
        .filter(|o| o.registered_components_only)
        .map(|o| collect_registered_components(doc, &o.global_names));

    walk_children(
        root,
        template_id,
        doc.source,
        doc.has_invalid_eof,
        config,
        registered_components.as_ref(),
        out,
    );
}

pub fn check_module(
    source: &str,
    filename: &str,
    config: &TemplateRestrictionConfig,
    out: &mut Vec<Finding>,
) {
    if let Some(opts) = config.no_irregular_whitespace {
        check_no_irregular_whitespace_module(source, filename, opts, out);
    }
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    has_invalid_eof: bool,
    config: &TemplateRestrictionConfig,
    registered_components: Option<&FxHashSet<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Text(_) => {
                if let Some(opts) = &config.no_bare_strings_in_template {
                    let decoded = decode_html_text_entities(node.span.slice(source));
                    if opts.has_bare_string(&decoded) {
                        out.push(Finding {
                            rule: RULE_NO_BARE_STRINGS_IN_TEMPLATE,
                            message: "Unexpected non-translated string used.".to_string(),
                            start: node.span.start,
                            end: node.span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
            NodeKind::Element(element) => {
                let raw_name = element.name.slice(source);

                if let Some(opts) = &config.no_restricted_html_elements {
                    check_no_restricted_html_elements(element, raw_name, opts, out);
                }

                if let Some(opts) = &config.component_name_in_template_casing
                    && !has_invalid_eof
                {
                    check_component_name_casing(
                        element,
                        raw_name,
                        opts,
                        registered_components,
                        out,
                    );
                }

                if has_v_pre(element, source) {
                    continue;
                }

                if let Some(opts) = &config.no_restricted_class {
                    check_no_restricted_class(element, source, opts, out);
                }
                if let Some(opts) = &config.no_restricted_static_attribute {
                    check_no_restricted_static_attribute(element, raw_name, source, opts, out);
                }
                if let Some(opts) = &config.no_restricted_v_bind {
                    check_no_restricted_v_bind(element, raw_name, source, opts, out);
                }
                if let Some(opts) = &config.no_restricted_v_on {
                    check_no_restricted_v_on(element, raw_name, source, opts, out);
                }
                if let Some(opts) = config.no_static_inline_styles {
                    check_no_static_inline_styles(element, source, opts, out);
                }
                if let Some(opts) = &config.no_bare_strings_in_template {
                    check_bare_strings_in_attrs(element, raw_name, source, opts, out);
                }

                walk_children(
                    root,
                    id,
                    source,
                    has_invalid_eof,
                    config,
                    registered_components,
                    out,
                );
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/no-restricted-class`
// ---------------------------------------------------------------------------

fn check_no_restricted_class(
    element: &Element<'_>,
    source: &str,
    options: &NoRestrictedClassOptions,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        match &attr.kind {
            AttributeKind::Plain if attr.name.slice(source) == "class" => {
                let Some(val) = attr.value else {
                    continue;
                };
                let val_span = quoted_value_span(val);
                for class_name in val.span.slice(source).split_whitespace() {
                    if options.matcher.is_match(class_name) {
                        out.push(Finding {
                            rule: RULE_NO_RESTRICTED_CLASS,
                            message: format!("'{class_name}' class is not allowed."),
                            start: val_span.start,
                            end: val_span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
            AttributeKind::Vue(dir)
                if matches!(dir.name.slice(source), "bind" | ":" | ".")
                    && dir
                        .argument
                        .is_some_and(|a| !a.dynamic && a.span.slice(source) == "class") =>
            {
                let Some(val) = attr.value else {
                    continue;
                };
                let raw = val.span.slice(source);
                let leading = raw.len() - raw.trim_start().len();
                let trimmed = raw.trim();
                let allocator = Allocator::default();
                let Ok(expr) = parse_expression(&allocator, trimmed) else {
                    continue;
                };
                let base = val.span.start + u32::try_from(leading).unwrap_or(0);
                check_restricted_class_expr(&expr, base, false, options, out);
            }
            _ => {}
        }
    }
}

fn check_restricted_class_expr(
    expr: &Expression<'_>,
    base: u32,
    text_only: bool,
    options: &NoRestrictedClassOptions,
    out: &mut Vec<Finding>,
) {
    let expr = unwrap_parens(expr);
    match expr {
        Expression::StringLiteral(lit) => {
            if let Some(val) = lit.value.as_str() {
                let s = lit.span;
                for cls in val.split_whitespace() {
                    if options.matcher.is_match(cls) {
                        out.push(Finding {
                            rule: RULE_NO_RESTRICTED_CLASS,
                            message: format!("'{cls}' class is not allowed."),
                            start: base + s.start,
                            end: base + s.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
        }
        Expression::TemplateLiteral(tpl) => {
            for (idx, q) in tpl.quasis.iter().enumerate() {
                if let Some(cooked) = q.value.cooked.as_ref().and_then(|c| c.as_str()) {
                    let s = q.span;
                    // ESTree `TemplateElement` includes the opening `` ` `` / `}` delimiter.
                    let start_adj = if idx == 0 { s.start.saturating_sub(1) } else { s.start };
                    for cls in cooked.split_whitespace() {
                        if options.matcher.is_match(cls) {
                            out.push(Finding {
                                rule: RULE_NO_RESTRICTED_CLASS,
                                message: format!("'{cls}' class is not allowed."),
                                start: base + start_adj,
                                end: base + s.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                }
            }
            for sub in &tpl.expressions {
                check_restricted_class_expr(sub, base, true, options, out);
            }
        }
        Expression::BinaryExpression(bin) if bin.operator == BinaryOperator::Addition => {
            check_restricted_class_expr(&bin.left, base, true, options, out);
            check_restricted_class_expr(&bin.right, base, true, options, out);
        }
        Expression::ObjectExpression(obj) if !text_only => {
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    continue;
                };
                if p.key.is_computed() {
                    continue;
                }
                let (key_span, key_str) = match &p.key {
                    PropertyKey::StaticIdentifier(id) => (id.span, Some(id.name.as_str())),
                    PropertyKey::StaticStringLiteral(lit) => (lit.span, lit.value.as_str()),
                    _ => continue,
                };
                if let Some(names) = key_str {
                    for cls in names.split_whitespace() {
                        if options.matcher.is_match(cls) {
                            out.push(Finding {
                                rule: RULE_NO_RESTRICTED_CLASS,
                                message: format!("'{cls}' class is not allowed."),
                                start: base + key_span.start,
                                end: base + key_span.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                }
            }
        }
        Expression::ArrayExpression(arr) if !text_only => {
            for el in &arr.elements {
                if let Some(e) = el.as_expression() {
                    check_restricted_class_expr(e, base, false, options, out);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// `vue/no-restricted-html-elements`, `no-restricted-static-attribute`,
// `no-restricted-v-bind`, `no-restricted-v-on`
// ---------------------------------------------------------------------------

fn check_no_restricted_html_elements(
    element: &Element<'_>,
    raw_name: &str,
    options: &NoRestrictedHtmlElementsOptions,
    out: &mut Vec<Finding>,
) {
    for entry in &options.entries {
        if entry.elements.iter().any(|e| e == raw_name) {
            let message = entry
                .message
                .clone()
                .unwrap_or_else(|| format!("Unexpected use of forbidden element {raw_name}."));
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_HTML_ELEMENTS,
                message,
                start: element.start_tag.start,
                end: element.start_tag.end,
                edits: Vec::new(),
            });
            return;
        }
    }
}

fn check_no_restricted_static_attribute(
    element: &Element<'_>,
    raw_tag: &str,
    source: &str,
    options: &NoRestrictedStaticAttributeOptions,
    out: &mut Vec<Finding>,
) {
    if options.entries.is_empty() {
        return;
    }
    for attr in &element.attributes {
        if !matches!(attr.kind, AttributeKind::Plain) {
            continue;
        }
        let key_name = attr.name.slice(source);
        for entry in &options.entries {
            if !entry.key.is_match(key_name) {
                continue;
            }
            if let Some(val_req) = &entry.value {
                let matched = match val_req {
                    RestrictedAttrValue::TrueBool => {
                        attr.value.is_none_or(|v| v.span.slice(source) == key_name)
                    }
                    RestrictedAttrValue::Pattern(pat) => {
                        attr.value.is_some_and(|v| pat.is_match(v.span.slice(source)))
                    }
                };
                if !matched {
                    continue;
                }
            }
            if let Some(el_pat) = &entry.element
                && !el_pat.is_match(raw_tag)
            {
                continue;
            }
            let message = entry.message.clone().unwrap_or_else(|| {
                let value_part = if entry.value.is_some() {
                    match attr.value {
                        None => "` set to `true".to_string(),
                        Some(v) => format!("=\"{}\"", v.span.slice(source)),
                    }
                } else {
                    String::new()
                };
                let on_part =
                    if entry.element.is_some() { format!(" on `<{raw_tag}>`") } else { String::new() };
                format!("Using `{key_name}{value_part}`{on_part} is not allowed.")
            });
            let span = attr.span();
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_STATIC_ATTRIBUTE,
                message,
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            break;
        }
    }
}

fn check_no_restricted_v_bind(
    element: &Element<'_>,
    raw_tag: &str,
    source: &str,
    options: &NoRestrictedVBindOptions,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "bind" | ":" | ".") {
            continue;
        }
        for entry in &options.entries {
            let arg_ok = match (&entry.argument, dir.argument) {
                (None, None) => true,
                (Some(pat), Some(arg)) if !arg.dynamic => pat.is_match(arg.span.slice(source)),
                _ => false,
            };
            if !arg_ok {
                continue;
            }
            if !entry
                .modifiers
                .iter()
                .all(|req| dir.modifiers.iter().any(|m| m.slice(source) == req))
            {
                continue;
            }
            if let Some(el_pat) = &entry.element
                && !el_pat.is_match(raw_tag)
            {
                continue;
            }
            let message = entry.message.clone().unwrap_or_else(|| {
                let vbind = if dir_raw == ":" { "" } else { "v-bind" };
                let arg = match dir.argument {
                    Some(a) if !a.dynamic => format!(":{}", a.span.slice(source)),
                    _ => String::new(),
                };
                let mods = if entry.modifiers.is_empty() {
                    String::new()
                } else {
                    format!(".{}", entry.modifiers.join("."))
                };
                let on =
                    if entry.element.is_some() { format!(" on `<{raw_tag}>`") } else { String::new() };
                format!("Using `{vbind}{arg}{mods}`{on} is not allowed.")
            });
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_V_BIND,
                message,
                start: attr.name.start,
                end: attr.name.end,
                edits: Vec::new(),
            });
            break;
        }
    }
}

fn check_no_restricted_v_on(
    element: &Element<'_>,
    raw_tag: &str,
    source: &str,
    options: &NoRestrictedVOnOptions,
    out: &mut Vec<Finding>,
) {
    if options.entries.is_empty() {
        return;
    }
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "on" | "@") {
            continue;
        }
        for entry in &options.entries {
            let arg_ok = match (&entry.argument, dir.argument) {
                (None, None) => true,
                (Some(pat), Some(arg)) if !arg.dynamic => pat.is_match(arg.span.slice(source)),
                _ => false,
            };
            if !arg_ok {
                continue;
            }
            if !entry
                .modifiers
                .iter()
                .all(|req| dir.modifiers.iter().any(|m| m.slice(source) == req))
            {
                continue;
            }
            if let Some(el_pat) = &entry.element
                && !el_pat.is_match(raw_tag)
            {
                continue;
            }
            let message = entry.message.clone().unwrap_or_else(|| {
                let von = if dir_raw == "@" { "" } else { "v-on" };
                let arg = match dir.argument {
                    Some(a) if !a.dynamic => {
                        let sep = if dir_raw == "@" { "@" } else { ":" };
                        format!("{sep}{}", a.span.slice(source))
                    }
                    _ => String::new(),
                };
                let mods = if entry.modifiers.is_empty() {
                    String::new()
                } else {
                    format!(".{}", entry.modifiers.join("."))
                };
                let target = if entry.element.is_some() {
                    format!("<{raw_tag}>")
                } else {
                    "element".to_string()
                };
                format!("Using `{von}{arg}{mods}` is not allowed on this {target}.")
            });
            out.push(Finding {
                rule: RULE_NO_RESTRICTED_V_ON,
                message,
                start: attr.name.start,
                end: attr.name.end,
                edits: Vec::new(),
            });
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/no-static-inline-styles`
// ---------------------------------------------------------------------------

fn check_no_static_inline_styles(
    element: &Element<'_>,
    source: &str,
    options: NoStaticInlineStylesOptions,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        match &attr.kind {
            AttributeKind::Plain if attr.name.slice(source) == "style" => {
                let span = attr.span();
                out.push(Finding {
                    rule: RULE_NO_STATIC_INLINE_STYLES,
                    message: "`style` attributes are forbidden.".to_string(),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
            AttributeKind::Vue(dir)
                if !options.allow_binding
                    && matches!(dir.name.slice(source), "bind" | ":" | ".")
                    && dir
                        .argument
                        .is_some_and(|a| !a.dynamic && a.span.slice(source) == "style") =>
            {
                let Some(val) = attr.value else {
                    continue;
                };
                let raw = val.span.slice(source);
                let leading = raw.len() - raw.trim_start().len();
                let trimmed = raw.trim();
                let allocator = Allocator::default();
                let Ok(expr) = parse_expression(&allocator, trimmed) else {
                    continue;
                };
                let base = val.span.start + u32::try_from(leading).unwrap_or(0);
                let spans = collect_static_style_spans(attr, unwrap_parens(&expr), base);
                for span in spans {
                    out.push(Finding {
                        rule: RULE_NO_STATIC_INLINE_STYLES,
                        message: "Static inline `style` is forbidden.".to_string(),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
}

fn collect_static_style_spans(
    attr: &Attribute<'_>,
    expr: &Expression<'_>,
    base: u32,
) -> Vec<Span> {
    let elements: Vec<&Expression<'_>> = match expr {
        Expression::ObjectExpression(_) => vec![expr],
        Expression::ArrayExpression(arr) => {
            let mut out = Vec::new();
            for el in &arr.elements {
                if let Some(e) = el.as_expression() {
                    out.push(unwrap_parens(e));
                }
            }
            out
        }
        _ => return Vec::new(),
    };

    let mut static_props = Vec::new();
    for el in elements {
        let Expression::ObjectExpression(obj) = el else {
            return static_props;
        };
        let mut all_static = true;
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                return static_props;
            };
            if p.key.is_computed() {
                return static_props;
            }
            let key_is_static = matches!(
                &p.key,
                PropertyKey::StaticIdentifier(_)
                    | PropertyKey::StaticStringLiteral(_)
                    | PropertyKey::StaticNumericLiteral(_)
            );
            let val_is_literal = matches!(
                unwrap_parens(&p.value),
                Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::BooleanLiteral(_)
                    | Expression::NullLiteral(_)
                    | Expression::BigIntLiteral(_)
                    | Expression::RegExpLiteral(_)
            );
            if key_is_static && val_is_literal {
                static_props.push(Span::new(base + p.span.start, base + p.span.end));
            } else {
                all_static = false;
            }
        }
        if !all_static {
            return static_props;
        }
    }

    vec![attr.span()]
}

// ---------------------------------------------------------------------------
// `vue/no-bare-strings-in-template`
// ---------------------------------------------------------------------------

fn check_bare_strings_in_attrs(
    element: &Element<'_>,
    raw_tag: &str,
    source: &str,
    options: &NoBareStringsOptions,
    out: &mut Vec<Finding>,
) {
    let target_attrs = options.target_attrs_for_tag(raw_tag);

    for attr in &element.attributes {
        let Some(val) = attr.value else {
            continue;
        };
        let val_span = quoted_value_span(val);
        match &attr.kind {
            AttributeKind::Plain => {
                let name = attr.name.slice(source);
                if target_attrs.contains(name) {
                    let decoded = decode_html_text_entities(val.span.slice(source));
                    if options.has_bare_string(&decoded) {
                        out.push(Finding {
                            rule: RULE_NO_BARE_STRINGS_IN_TEMPLATE,
                            message: format!("Unexpected non-translated string used in `{name}`."),
                            start: val_span.start,
                            end: val_span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
            AttributeKind::Vue(dir) => {
                let canon = canonical_directive_name(dir.name.slice(source));
                let full_dir = format!("v-{canon}");
                if !options.directives.iter().any(|d| d == &full_dir) {
                    continue;
                }
                let allocator = Allocator::default();
                let Ok(expr) = parse_expression(&allocator, val.span.slice(source)) else {
                    continue;
                };
                let str_val = match unwrap_parens(&expr) {
                    Expression::StringLiteral(lit) => lit.value.as_str().map(str::to_string),
                    Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => tpl
                        .quasis
                        .first()
                        .and_then(|q| q.value.cooked.as_ref())
                        .and_then(|c| c.as_str())
                        .map(str::to_string),
                    _ => None,
                };
                if let Some(s) = str_val
                    && options.has_bare_string(&s)
                {
                    out.push(Finding {
                        rule: RULE_NO_BARE_STRINGS_IN_TEMPLATE,
                        message: format!("Unexpected non-translated string used in `{full_dir}`."),
                        start: val_span.start,
                        end: val_span.end,
                        edits: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/no-irregular-whitespace`
// ---------------------------------------------------------------------------

const fn is_irregular_ws(ch: char) -> bool {
    matches!(
        ch,
        '\u{000C}'
            | '\u{000B}'
            | '\u{0085}'
            | '\u{FEFF}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{180E}'
            | '\u{2000}'..='\u{200B}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

const fn is_irregular_line_term(ch: char) -> bool {
    matches!(ch, '\u{2028}' | '\u{2029}')
}

fn find_irregular_whitespace_spans(source: &str) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if is_irregular_ws(ch) {
            let mut end = start + ch.len_utf8();
            while let Some(&(next_idx, next_ch)) = chars.peek() {
                if is_irregular_ws(next_ch) {
                    end = next_idx + next_ch.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            out.push((u32::try_from(start).unwrap_or(0), u32::try_from(end).unwrap_or(0)));
        } else if is_irregular_line_term(ch) {
            let end = start + ch.len_utf8();
            out.push((u32::try_from(start).unwrap_or(0), u32::try_from(end).unwrap_or(0)));
        }
    }
    out
}

fn check_no_irregular_whitespace_sfc(
    doc: &SfcDocument<'_>,
    options: NoIrregularWhitespaceOptions,
    out: &mut Vec<Finding>,
) {
    let mut spans = find_irregular_whitespace_spans(doc.source);
    if spans.is_empty() {
        return;
    }

    let mut allowed_ranges: Vec<(u32, u32)> = Vec::new();
    let mut excluded_ranges: Vec<(u32, u32)> = Vec::new();

    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        let tmpl_span = root[tmpl_id].span;
        allowed_ranges.push((tmpl_span.start, tmpl_span.end));
        collect_template_ws_exclusions(root, tmpl_id, doc.source, options, &mut excluded_ranges);
    }

    for script in &doc.scripts {
        allowed_ranges.push((script.content_span.start, script.content_span.end));
        collect_js_ws_exclusions(
            script.content,
            script.content_span.start,
            script_source_type(script.lang),
            options,
            &mut excluded_ranges,
        );
    }

    spans.retain(|&(start, _)| {
        allowed_ranges.iter().any(|&(a, b)| a <= start && start < b)
            && !excluded_ranges.iter().any(|&(a, b)| a <= start && start < b)
    });

    for (start, end) in spans {
        out.push(Finding {
            rule: RULE_NO_IRREGULAR_WHITESPACE,
            message: "Irregular whitespace not allowed.".to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    }
}

fn check_no_irregular_whitespace_module(
    source: &str,
    filename: &str,
    options: NoIrregularWhitespaceOptions,
    out: &mut Vec<Finding>,
) {
    let mut spans = find_irregular_whitespace_spans(source);
    if spans.is_empty() {
        return;
    }
    let mut excluded = Vec::new();
    let st = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::ts());
    collect_js_ws_exclusions(source, 0, st, options, &mut excluded);
    spans.retain(|&(start, _)| !excluded.iter().any(|&(a, b)| a <= start && start < b));
    for (start, end) in spans {
        out.push(Finding {
            rule: RULE_NO_IRREGULAR_WHITESPACE,
            message: "Irregular whitespace not allowed.".to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    }
}

fn collect_template_ws_exclusions(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    options: NoIrregularWhitespaceOptions,
    excluded: &mut Vec<(u32, u32)>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Comment(_) if options.skip_comments => {
                excluded.push((node.span.start, node.span.end));
            }
            NodeKind::Text(_) if options.skip_html_text_contents => {
                excluded.push((node.span.start, node.span.end));
            }
            NodeKind::Interpolation(_) => {
                let expr_span = oxc_htmlish_parser::ast::Interpolation::expression(node.span);
                collect_js_ws_exclusions(
                    expr_span.slice(source),
                    expr_span.start,
                    SourceType::ts(),
                    options,
                    excluded,
                );
            }
            NodeKind::Element(el) => {
                let v_pre = has_v_pre(el, source);
                for attr in &el.attributes {
                    let Some(val) = attr.value else {
                        continue;
                    };
                    match &attr.kind {
                        AttributeKind::Plain if options.skip_html_attribute_values => {
                            let q = quoted_value_span(val);
                            excluded.push((q.start, q.end));
                        }
                        AttributeKind::Vue(_) if !v_pre => {
                            collect_js_ws_exclusions(
                                val.span.slice(source),
                                val.span.start,
                                SourceType::ts(),
                                options,
                                excluded,
                            );
                        }
                        _ => {}
                    }
                }
                if !v_pre {
                    collect_template_ws_exclusions(root, id, source, options, excluded);
                }
            }
            _ => {}
        }
    }
}

fn collect_js_ws_exclusions(
    code: &str,
    base: u32,
    source_type: SourceType,
    options: NoIrregularWhitespaceOptions,
    excluded: &mut Vec<(u32, u32)>,
) {
    struct JsSkipVisitor<'a> {
        base: u32,
        options: NoIrregularWhitespaceOptions,
        excluded: &'a mut Vec<(u32, u32)>,
    }

    impl<'a> Visit<'a> for JsSkipVisitor<'_> {
        fn visit_string_literal(&mut self, lit: &oxc_ast::ast::StringLiteral<'a>) {
            if self.options.skip_strings {
                self.excluded.push((self.base + lit.span.start, self.base + lit.span.end));
            }
        }
        fn visit_reg_exp_literal(&mut self, lit: &oxc_ast::ast::RegExpLiteral<'a>) {
            if self.options.skip_reg_exps {
                self.excluded.push((self.base + lit.span.start, self.base + lit.span.end));
            }
        }
        fn visit_template_element(&mut self, el: &oxc_ast::ast::TemplateElement<'a>) {
            if self.options.skip_templates {
                self.excluded.push((self.base + el.span.start, self.base + el.span.end));
            }
        }
    }

    let allocator = Allocator::default();
    let parsed = Source::from_str(code, source_type, &allocator).parse();
    if options.skip_comments {
        for comment in &parsed.program.comments {
            excluded.push((base + comment.span.start, base + comment.span.end));
        }
    }

    let mut visitor = JsSkipVisitor { base, options, excluded };
    visitor.visit_program(&parsed.program);
}

// ---------------------------------------------------------------------------
// `vue/component-name-in-template-casing`
// ---------------------------------------------------------------------------

fn check_component_name_casing(
    element: &Element<'_>,
    raw_name: &str,
    options: &ComponentNameInTemplateCasingOptions,
    registered_components: Option<&FxHashSet<String>>,
    out: &mut Vec<Finding>,
) {
    if options.ignores.is_match(raw_name)
        || is_platform_tag(raw_name)
        || matches!(element.key, "template" | "slot" | "component")
        || raw_name.eq_ignore_ascii_case("template")
        || raw_name.eq_ignore_ascii_case("slot")
        || raw_name.eq_ignore_ascii_case("component")
    {
        return;
    }

    let component_name = raw_name.split('.').next().unwrap_or(raw_name);
    if let Some(registered) = registered_components
        && !registered.contains(&pascal_case(component_name))
        && !options.global_patterns.is_match(raw_name)
    {
        return;
    }

    let valid = match options.casing {
        ComponentTemplateCasing::PascalCase => is_pascal_case(component_name),
        ComponentTemplateCasing::KebabCase => is_kebab_case(component_name),
    };
    if valid {
        return;
    }

    let converted_base = match options.casing {
        ComponentTemplateCasing::PascalCase => {
            let c = pascal_case(component_name);
            if is_pascal_case(&c) { c } else { component_name.to_string() }
        }
        ComponentTemplateCasing::KebabCase => {
            let c = kebab_case(component_name);
            if is_kebab_case(&c) { c } else { component_name.to_string() }
        }
    };
    let converted = format!("{converted_base}{}", &raw_name[component_name.len()..]);

    let open_start = element.start_tag.start;
    let open_end = element.name.end;
    let mut edits = vec![Edit {
        start: open_start,
        end: open_end,
        text: format!("<{converted}"),
    }];
    if let Some(end_tag) = element.end_tag {
        let close_end = end_tag.span.start + 2 + u32::try_from(raw_name.len()).unwrap_or(0);
        edits.push(Edit {
            start: end_tag.span.start,
            end: close_end.min(end_tag.span.end),
            text: format!("</{converted}"),
        });
    }

    out.push(Finding {
        rule: RULE_COMPONENT_NAME_IN_TEMPLATE_CASING,
        message: format!("Component name \"{raw_name}\" is not {}.", options.casing.as_str()),
        start: open_start,
        end: open_end,
        edits,
    });
}

fn collect_registered_components(
    doc: &SfcDocument<'_>,
    global_names: &FxHashSet<String>,
) -> FxHashSet<String> {
    let mut registered = global_names.clone();

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let parsed =
            Source::from_str(script.content, script_source_type(script.lang), &allocator).parse();

        if script.setup {
            for stmt in &parsed.program.body {
                match stmt {
                    Statement::ImportDeclaration(import) => {
                        if import.import_kind.is_type() {
                            continue;
                        }
                        if let Some(specifiers) = &import.specifiers {
                            for spec in specifiers {
                                match spec {
                                    ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                        registered.insert(s.local.name.as_str().to_string());
                                    }
                                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                        registered.insert(s.local.name.as_str().to_string());
                                    }
                                    ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                        if !s.import_kind.is_type() {
                                            registered.insert(s.local.name.as_str().to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Statement::VariableDeclaration(decl) => {
                        for d in &decl.declarations {
                            collect_binding_names_for_components(&d.id, &mut registered);
                        }
                    }
                    Statement::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            registered.insert(id.name.as_str().to_string());
                        }
                    }
                    Statement::ClassDeclaration(c) => {
                        if let Some(id) = &c.id {
                            registered.insert(id.name.as_str().to_string());
                        }
                    }
                    _ => {}
                }
            }
        } else {
            struct ComponentsCollector<'a> {
                registered: &'a mut FxHashSet<String>,
            }
            impl ComponentsCollector<'_> {
                fn collect_from_options_obj(&mut self, obj: &ObjectExpression<'_>) {
                    for prop in &obj.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = prop else {
                            continue;
                        };
                        let is_components = match &p.key {
                            PropertyKey::StaticIdentifier(id) => id.name == "components",
                            PropertyKey::StaticStringLiteral(lit) => {
                                lit.value.as_str() == Some("components")
                            }
                            _ => false,
                        };
                        if !is_components {
                            continue;
                        }
                        if let Expression::ObjectExpression(comp_obj) = unwrap_parens(&p.value) {
                            for comp_prop in &comp_obj.properties {
                                if let ObjectPropertyKind::ObjectProperty(cp) = comp_prop {
                                    let name = match &cp.key {
                                        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                                        PropertyKey::StaticStringLiteral(lit) => lit.value.as_str(),
                                        _ => None,
                                    };
                                    if let Some(n) = name {
                                        self.registered.insert(pascal_case(n));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            impl<'a> Visit<'a> for ComponentsCollector<'_> {
                fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
                    let is_vue_wrapper = match &call.callee {
                        Expression::Identifier(id) => {
                            matches!(id.name.as_str(), "defineComponent" | "defineNuxtComponent")
                        }
                        Expression::StaticMemberExpression(m) => m.property.name == "extend",
                        _ => false,
                    };
                    if is_vue_wrapper
                        && let Some(Argument::ObjectExpression(obj)) = call.arguments.first()
                    {
                        self.collect_from_options_obj(obj);
                    }
                    walk::walk_call_expression(self, call);
                }
            }

            let mut collector = ComponentsCollector { registered: &mut registered };
            for stmt in &parsed.program.body {
                if let Statement::ExportDefaultDeclaration(exp) = stmt
                    && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &exp.declaration
                {
                    collector.collect_from_options_obj(obj);
                }
            }
            collector.visit_program(&parsed.program);
        }
    }

    registered
}

fn collect_binding_names_for_components(
    pat: &oxc_ast::ast::BindingPattern<'_>,
    out: &mut FxHashSet<String>,
) {
    match pat {
        oxc_ast::ast::BindingPattern::BindingIdentifier(id) => {
            out.insert(id.name.as_str().to_string());
        }
        oxc_ast::ast::BindingPattern::ObjectPattern(obj) => {
            for p in &obj.properties {
                collect_binding_names_for_components(&p.value, out);
            }
            if let Some(rest) = &obj.rest {
                collect_binding_names_for_components(&rest.argument, out);
            }
        }
        oxc_ast::ast::BindingPattern::ArrayPattern(arr) => {
            for el in &arr.elements {
                if let Some(p) = el.as_binding_pattern() {
                    collect_binding_names_for_components(p, out);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_binding_names_for_components(&rest.argument, out);
            }
        }
        oxc_ast::ast::BindingPattern::AssignmentPattern(a) => {
            collect_binding_names_for_components(&a.left, out);
        }
    }
}

fn decode_html_text_entities(input: &str) -> String {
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
            if let Some(decoded) = decode_common_html_entity(body) {
                out.push_str(decoded);
                i += 1 + semi_rel + 1;
                continue;
            }
            if let Some(ch) = decode_numeric_entity(body) {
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

fn decode_common_html_entity(body: &str) -> Option<&'static str> {
    match body {
        "amp" | "AMP" => Some("&"),
        "lt" | "LT" => Some("<"),
        "gt" | "GT" => Some(">"),
        "quot" | "QUOT" => Some("\""),
        "apos" => Some("'"),
        "nbsp" => Some("\u{00A0}"),
        "Tab" => Some("\t"),
        "NewLine" => Some("\n"),
        "lpar" => Some("("),
        "rpar" => Some(")"),
        "comma" => Some(","),
        "period" => Some("."),
        "plus" => Some("+"),
        "equals" => Some("="),
        "ast" | "midast" => Some("*"),
        "sol" => Some("/"),
        "num" => Some("#"),
        "percnt" => Some("%"),
        "excl" => Some("!"),
        "quest" => Some("?"),
        "colon" => Some(":"),
        "lsqb" | "lbrack" => Some("["),
        "rsqb" | "rbrack" => Some("]"),
        "lcub" | "lbrace" => Some("{"),
        "rcub" | "rbrace" => Some("}"),
        "verbar" | "vert" | "VerticalLine" => Some("|"),
        "middot" => Some("\u{00B7}"),
        "bull" | "bullet" => Some("\u{2022}"),
        "hyphen" | "dash" => Some("\u{2010}"),
        "ndash" => Some("\u{2013}"),
        "mdash" => Some("\u{2014}"),
        "minus" => Some("\u{2212}"),
        "copy" | "COPY" => Some("\u{00A9}"),
        "reg" | "REG" => Some("\u{00AE}"),
        "trade" => Some("\u{2122}"),
        "hellip" => Some("\u{2026}"),
        "times" => Some("\u{00D7}"),
        _ => None,
    }
}

fn decode_numeric_entity(body: &str) -> Option<char> {
    let code = if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(dec) = body.strip_prefix('#') {
        dec.parse::<u32>().ok()?
    } else {
        return None;
    };
    char::from_u32(code)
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
