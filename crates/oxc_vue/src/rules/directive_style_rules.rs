//! Template directive style & shorthand rules:
//! - `vue/attribute-hyphenation`
//! - `vue/v-bind-style`
//! - `vue/v-on-style`
//! - `vue/v-slot-style`
//! - `vue/v-on-event-hyphenation`
//! - `vue/slot-name-casing`
//! - `vue/this-in-template`
//! - `vue/prefer-true-attribute-shorthand`
//! - `vue/prefer-v-model`

use cow_utils::CowUtils;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentOperator, BindingPattern, CatchClause,
    ComputedMemberExpression, Expression, Function, IdentifierReference, Statement,
    StaticMemberExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{Attribute, AttributeKind, Element, Interpolation, NodeId, NodeKind, Root},
};
use oxc_parser::{ParseOptions, Source};
use oxc_span::{GetSpan, SourceType};
use phf::{Set, phf_set};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    casing::{camel_case, is_camel_case, is_kebab_case, kebab_case},
    expr::{
        extract_slot_binding_names, extract_v_for_binding_names, parse_expression, split_v_for_raw,
        unwrap_parens,
    },
    regex_match::PatternMatcher,
    sfc::{SfcDocument, get_plain_attr, has_v_pre, is_custom_component},
};

pub const RULE_ATTRIBUTE_HYPHENATION: &str = "vue/attribute-hyphenation";
pub const RULE_V_BIND_STYLE: &str = "vue/v-bind-style";
pub const RULE_V_ON_STYLE: &str = "vue/v-on-style";
pub const RULE_V_SLOT_STYLE: &str = "vue/v-slot-style";
pub const RULE_V_ON_EVENT_HYPHENATION: &str = "vue/v-on-event-hyphenation";
pub const RULE_SLOT_NAME_CASING: &str = "vue/slot-name-casing";
pub const RULE_THIS_IN_TEMPLATE: &str = "vue/this-in-template";
pub const RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND: &str = "vue/prefer-true-attribute-shorthand";
pub const RULE_PREFER_V_MODEL: &str = "vue/prefer-v-model";

static JS_RESERVED: Set<&'static str> = phf_set! {
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete",
    "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if",
    "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw",
    "true", "try", "typeof", "var", "void", "while", "with", "yield", "let", "static",
    "implements", "interface", "package", "private", "protected", "public", "await", "abstract",
    "boolean", "byte", "char", "double", "final", "float", "goto", "int", "long", "native",
    "short", "synchronized", "throws", "transient", "volatile",
    // Vue template globals
    "Infinity", "undefined", "NaN", "isFinite", "isNaN", "parseFloat", "parseInt", "decodeURI",
    "decodeURIComponent", "encodeURI", "encodeURIComponent", "Math", "Number", "Date", "Array",
    "Object", "Boolean", "String", "RegExp", "Map", "Set", "JSON", "Intl", "BigInt", "console",
    "globalThis",
};

const SVG_ATTRIBUTES_WEIRD_CASE: &[&str] = &[
    "accent-height", "alignment-baseline", "arabic-form", "attributeName", "attributeType",
    "baseFrequency", "baseline-shift", "baseProfile", "calcMode", "cap-height", "clipPathUnits",
    "clip-path", "clip-rule", "color-interpolation", "color-interpolation-filters", "color-profile",
    "color-rendering", "contentScriptType", "contentStyleType", "diffuseConstant",
    "dominant-baseline", "edgeMode", "enable-background", "externalResourcesRequired",
    "fill-opacity", "fill-rule", "filterRes", "filterUnits", "flood-color", "flood-opacity",
    "font-family", "font-size", "font-size-adjust", "font-stretch", "font-style", "font-variant",
    "font-weight", "glyph-name", "glyph-orientation-horizontal", "glyph-orientation-vertical",
    "glyphRef", "gradientTransform", "gradientUnits", "horiz-adv-x", "horiz-origin-x",
    "image-rendering", "kernelMatrix", "kernelUnitLength", "keyPoints", "keySplines", "keyTimes",
    "lengthAdjust", "letter-spacing", "lighting-color", "limitingConeAngle", "marker-end",
    "marker-mid", "marker-start", "markerHeight", "markerUnits", "markerWidth",
    "maskContentUnits", "maskUnits", "numOctaves", "overline-position", "overline-thickness",
    "panose-1", "paint-order", "pathLength", "patternContentUnits", "patternTransform",
    "patternUnits", "pointer-events", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha",
    "preserveAspectRatio", "primitiveUnits", "referrerPolicy", "refX", "refY", "rendering-intent",
    "repeatCount", "repeatDur", "requiredExtensions", "requiredFeatures", "shape-rendering",
    "specularConstant", "specularExponent", "spreadMethod", "startOffset", "stdDeviation",
    "stitchTiles", "stop-color", "stop-opacity", "strikethrough-position",
    "strikethrough-thickness", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap",
    "stroke-linejoin", "stroke-miterlimit", "stroke-opacity", "stroke-width", "surfaceScale",
    "systemLanguage", "tableValues", "targetX", "targetY", "text-anchor", "text-decoration",
    "text-rendering", "textLength", "transform-origin", "underline-position",
    "underline-thickness", "unicode-bidi", "unicode-range", "units-per-em", "v-alphabetic",
    "v-hanging", "v-ideographic", "v-mathematical", "vector-effect", "vert-adv-y",
    "vert-origin-x", "vert-origin-y", "viewBox", "viewTarget", "word-spacing", "writing-mode",
    "x-height", "xChannelSelector", "yChannelSelector", "zoomAndPan",
];

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlwaysNever {
    #[default]
    Always,
    Never,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawAttrHyphenationSecond {
    ignore: Vec<String>,
    ignore_tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AttributeHyphenationOptions {
    pub style: AlwaysNever,
    pub ignore: Vec<String>,
    pub ignore_tags: PatternMatcher,
}

impl Default for AttributeHyphenationOptions {
    fn default() -> Self {
        Self {
            style: AlwaysNever::Always,
            ignore: Vec::new(),
            ignore_tags: PatternMatcher::default(),
        }
    }
}

impl AttributeHyphenationOptions {
    /// Parse ESLint options `["always" | "never", { ignore?: string[], ignoreTags?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let (style, second) = match raw {
            [] => return Ok(Self::default()),
            [first] => (
                serde_json::from_value::<AlwaysNever>(first.clone())
                    .map_err(|error| error.to_string())?,
                RawAttrHyphenationSecond::default(),
            ),
            [first, sec] => (
                serde_json::from_value::<AlwaysNever>(first.clone())
                    .map_err(|error| error.to_string())?,
                serde_json::from_value::<RawAttrHyphenationSecond>(sec.clone())
                    .map_err(|error| error.to_string())?,
            ),
            _ => return Err(format!("Expected at most 2 options, received {}.", raw.len())),
        };
        for item in &second.ignore {
            if item.trim().is_empty() || item.ends_with(":exit") {
                return Err(format!("Invalid ignore pattern '{item}'."));
            }
        }
        Ok(Self {
            style,
            ignore: second.ignore,
            ignore_tags: PatternMatcher::compile(&second.ignore_tags)?,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShorthandLongform {
    #[default]
    Shorthand,
    Longform,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SameNameShorthandMode {
    Always,
    Never,
    #[default]
    Ignore,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawVBindStyleSecond {
    same_name_shorthand: SameNameShorthandMode,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VBindStyleOptions {
    pub style: ShorthandLongform,
    pub same_name_shorthand: SameNameShorthandMode,
}

impl VBindStyleOptions {
    /// Parse ESLint options `["shorthand" | "longform", { sameNameShorthand?: "always" | "never" | "ignore" }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                style: serde_json::from_value(first.clone()).map_err(|error| error.to_string())?,
                same_name_shorthand: SameNameShorthandMode::Ignore,
            }),
            [first, second] => {
                let style =
                    serde_json::from_value(first.clone()).map_err(|error| error.to_string())?;
                let rest: RawVBindStyleSecond =
                    serde_json::from_value(second.clone()).map_err(|error| error.to_string())?;
                Ok(Self { style, same_name_shorthand: rest.same_name_shorthand })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VOnStyleOptions {
    pub style: ShorthandLongform,
}

impl VOnStyleOptions {
    /// Parse ESLint options `["shorthand" | "longform"]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                style: serde_json::from_value(first.clone()).map_err(|error| error.to_string())?,
            }),
            _ => Err(format!("Expected at most 1 option, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VSlotStyleMode {
    Shorthand,
    Longform,
    VSlot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VSlotNamedMode {
    Shorthand,
    Longform,
}

impl From<VSlotNamedMode> for VSlotStyleMode {
    fn from(m: VSlotNamedMode) -> Self {
        match m {
            VSlotNamedMode::Shorthand => Self::Shorthand,
            VSlotNamedMode::Longform => Self::Longform,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawVSlotStyleObj {
    at_component: Option<VSlotStyleMode>,
    default: Option<VSlotStyleMode>,
    named: Option<VSlotNamedMode>,
}

#[derive(Debug, Clone, Copy)]
pub struct VSlotStyleOptions {
    pub at_component: VSlotStyleMode,
    pub default_slot: VSlotStyleMode,
    pub named: VSlotStyleMode,
}

impl Default for VSlotStyleOptions {
    fn default() -> Self {
        Self {
            at_component: VSlotStyleMode::VSlot,
            default_slot: VSlotStyleMode::Shorthand,
            named: VSlotStyleMode::Shorthand,
        }
    }
}

impl VSlotStyleOptions {
    /// Parse ESLint options `["shorthand" | "longform" | { atComponent?, default?, named? }]`.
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
        if raw[0].is_string() {
            let mode: VSlotNamedMode =
                serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
            let m = VSlotStyleMode::from(mode);
            return Ok(Self { at_component: m, default_slot: m, named: m });
        }
        let parsed: RawVSlotStyleObj =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let mut opts = Self::default();
        if let Some(v) = parsed.at_component {
            opts.at_component = v;
        }
        if let Some(v) = parsed.default {
            opts.default_slot = v;
        }
        if let Some(v) = parsed.named {
            opts.named = v.into();
        }
        Ok(opts)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawVOnEventHyphenationSecond {
    autofix: bool,
    ignore: Vec<String>,
    ignore_tags: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct VOnEventHyphenationOptions {
    pub style: AlwaysNever,
    pub autofix: bool,
    pub ignore: Vec<String>,
    pub ignore_tags: PatternMatcher,
}

impl VOnEventHyphenationOptions {
    /// Parse ESLint options `["always" | "never", { autofix?, ignore?, ignoreTags? }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let (style, second) = match raw {
            [] => return Ok(Self::default()),
            [first] => (
                serde_json::from_value::<AlwaysNever>(first.clone())
                    .map_err(|error| error.to_string())?,
                RawVOnEventHyphenationSecond::default(),
            ),
            [first, sec] => (
                serde_json::from_value::<AlwaysNever>(first.clone())
                    .map_err(|error| error.to_string())?,
                serde_json::from_value::<RawVOnEventHyphenationSecond>(sec.clone())
                    .map_err(|error| error.to_string())?,
            ),
            _ => return Err(format!("Expected at most 2 options, received {}.", raw.len())),
        };
        for item in &second.ignore {
            if item.trim().is_empty() || item.ends_with(":exit") {
                return Err(format!("Invalid ignore pattern '{item}'."));
            }
        }
        Ok(Self {
            style,
            autofix: second.autofix,
            ignore: second.ignore,
            ignore_tags: PatternMatcher::compile(&second.ignore_tags)?,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SlotNameCasingOption {
    #[default]
    #[serde(rename = "camelCase")]
    CamelCase,
    #[serde(rename = "kebab-case")]
    KebabCase,
    #[serde(rename = "singleword")]
    Singleword,
}

impl SlotNameCasingOption {
    /// Parse ESLint options `["camelCase" | "kebab-case" | "singleword"]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => serde_json::from_value(first.clone()).map_err(|error| error.to_string()),
            _ => Err(format!("Expected at most 1 option, received {}.", raw.len())),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::CamelCase => "camelCase",
            Self::KebabCase => "kebab-case",
            Self::Singleword => "singleword",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThisInTemplateMode {
    Always,
    #[default]
    Never,
}

impl ThisInTemplateMode {
    /// Parse ESLint options `["always" | "never"]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => serde_json::from_value(first.clone()).map_err(|error| error.to_string()),
            _ => Err(format!("Expected at most 1 option, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawPreferTrueSecond {
    except: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct PreferTrueAttributeShorthandOptions {
    pub style: AlwaysNever,
    pub except: PatternMatcher,
}

impl PreferTrueAttributeShorthandOptions {
    /// Parse ESLint options `["always" | "never", { except?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                style: serde_json::from_value(first.clone()).map_err(|error| error.to_string())?,
                except: PatternMatcher::default(),
            }),
            [first, second] => {
                let style =
                    serde_json::from_value(first.clone()).map_err(|error| error.to_string())?;
                let rest: RawPreferTrueSecond =
                    serde_json::from_value(second.clone()).map_err(|error| error.to_string())?;
                Ok(Self { style, except: PatternMatcher::compile(&rest.except)? })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

// ---------------------------------------------------------------------------
// Config & Entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct DirectiveStyleConfig {
    pub attribute_hyphenation: Option<AttributeHyphenationOptions>,
    pub v_bind_style: Option<VBindStyleOptions>,
    pub v_on_style: Option<VOnStyleOptions>,
    pub v_slot_style: Option<VSlotStyleOptions>,
    pub v_on_event_hyphenation: Option<VOnEventHyphenationOptions>,
    pub slot_name_casing: Option<SlotNameCasingOption>,
    pub this_in_template: Option<ThisInTemplateMode>,
    pub prefer_true_attribute_shorthand: Option<PreferTrueAttributeShorthandOptions>,
    pub prefer_v_model: bool,
}

impl DirectiveStyleConfig {
    pub const fn any_enabled(&self) -> bool {
        self.attribute_hyphenation.is_some()
            || self.v_bind_style.is_some()
            || self.v_on_style.is_some()
            || self.v_slot_style.is_some()
            || self.v_on_event_hyphenation.is_some()
            || self.slot_name_casing.is_some()
            || self.this_in_template.is_some()
            || self.prefer_true_attribute_shorthand.is_some()
            || self.prefer_v_model
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &DirectiveStyleConfig, out: &mut Vec<Finding>) {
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
    let mut scope_vars: Vec<Vec<String>> = Vec::new();
    walk_children(root, template_id, doc.source, config, &mut scope_vars, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    config: &DirectiveStyleConfig,
    scope_vars: &mut Vec<Vec<String>>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                if let Some(mode) = config.this_in_template {
                    let expr_span = Interpolation::expression(node.span);
                    check_this_in_expr(expr_span, source, mode, scope_vars, false, out);
                }
            }
            NodeKind::Element(element) => {
                if has_v_pre(element, source) {
                    continue;
                }

                let own_vars = collect_element_vars(element, source);
                let pushed = !own_vars.is_empty();
                if pushed {
                    scope_vars.push(own_vars);
                }

                if let Some(opts) = &config.attribute_hyphenation {
                    check_attribute_hyphenation(element, source, opts, out);
                }
                if let Some(opts) = config.v_bind_style {
                    check_v_bind_style(element, source, opts, out);
                }
                if let Some(opts) = config.v_on_style {
                    check_v_on_style(element, source, opts, out);
                }
                if let Some(opts) = config.v_slot_style {
                    check_v_slot_style(element, source, opts, out);
                }
                if let Some(opts) = &config.v_on_event_hyphenation {
                    check_v_on_event_hyphenation(element, source, opts, out);
                }
                if let Some(casing) = config.slot_name_casing
                    && element.key == "slot"
                {
                    check_slot_name_casing(element, source, casing, out);
                }
                if let Some(mode) = config.this_in_template {
                    check_this_in_element_directives(element, source, mode, scope_vars, out);
                }
                if let Some(opts) = &config.prefer_true_attribute_shorthand {
                    check_prefer_true_shorthand(element, source, opts, out);
                }
                if config.prefer_v_model {
                    check_prefer_v_model(element, source, out);
                }

                walk_children(root, id, source, config, scope_vars, out);

                if pushed {
                    scope_vars.pop();
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/attribute-hyphenation`
// ---------------------------------------------------------------------------

fn check_attribute_hyphenation(
    element: &Element<'_>,
    source: &str,
    options: &AttributeHyphenationOptions,
    out: &mut Vec<Finding>,
) {
    let raw_tag = element.name.slice(source);
    if (!is_custom_component(element, source) && element.key != "slot")
        || options.ignore_tags.is_match(raw_tag)
    {
        return;
    }

    let use_hyphenated = options.style == AlwaysNever::Always;

    for attr in &element.attributes {
        let name = match &attr.kind {
            AttributeKind::Plain => attr.name.slice(source),
            AttributeKind::Vue(dir) => {
                let dir_name = dir.name.slice(source);
                if dir_name == "."
                    || (matches!(dir_name, "bind" | ":")
                        && dir.modifiers.iter().any(|m| matches!(m.slice(source), "prop" | "attr")))
                {
                    continue;
                }
                if !matches!(dir_name, "bind" | ":" | "model") {
                    continue;
                }
                let Some(arg) = dir.argument else {
                    continue;
                };
                if arg.dynamic {
                    continue;
                }
                arg.span.slice(source)
            }
            _ => continue,
        };

        if is_ignored_attr_hyphenation(name, use_hyphenated, &options.ignore) {
            continue;
        }

        let key_text = attr.name.slice(source);
        let can_fix = !key_text.contains('_')
            && key_text.strip_suffix(".sync").is_none()
            && !name.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
        let edits = if can_fix {
            let converted = if use_hyphenated {
                let c = kebab_case(name);
                if is_kebab_case(&c) { c } else { name.to_string() }
            } else {
                let c = camel_case(name);
                if is_camel_case(&c) { c } else { name.to_string() }
            };
            let new_key = key_text.cow_replacen(name, &converted, 1).into_owned();
            vec![Edit { start: attr.name.start, end: attr.name.end, text: new_key }]
        } else {
            Vec::new()
        };

        let span = attr.span();
        out.push(Finding {
            rule: RULE_ATTRIBUTE_HYPHENATION,
            message: if use_hyphenated {
                format!("Attribute '{key_text}' must be hyphenated.")
            } else {
                format!("Attribute '{key_text}' can't be hyphenated.")
            },
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

fn is_ignored_attr_hyphenation(value: &str, use_hyphenated: bool, user_ignore: &[String]) -> bool {
    if value.contains("data-")
        || value.contains("aria-")
        || value.contains("slot-scope")
        || SVG_ATTRIBUTES_WEIRD_CASE.iter().any(|s| value.contains(s))
        || user_ignore.iter().any(|ig| value.contains(ig.as_str()))
    {
        return true;
    }
    if use_hyphenated { value.cow_to_ascii_lowercase() == value } else { !value.contains('-') }
}

// ---------------------------------------------------------------------------
// `vue/v-bind-style`
// ---------------------------------------------------------------------------

fn check_v_bind_style(
    element: &Element<'_>,
    source: &str,
    options: VBindStyleOptions,
    out: &mut Vec<Finding>,
) {
    let prefer_shorthand = options.style == ShorthandLongform::Shorthand;

    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "bind" | ":" | ".") {
            continue;
        }
        let Some(arg) = dir.argument else {
            continue;
        };

        // 1. Check same-name shorthand (`:foo` vs `:foo="foo"`).
        if options.same_name_shorthand != SameNameShorthandMode::Ignore
            && !arg.dynamic
            && is_same_name_bind(attr, arg.span.slice(source), source)
        {
            let is_shorthand_val = attr.value.is_none();
            let want_shorthand_val = options.same_name_shorthand == SameNameShorthandMode::Always;
            if is_shorthand_val != want_shorthand_val {
                let span = attr.span();
                let edits = if want_shorthand_val {
                    let cut_start = dir.modifiers.last().map_or(arg.span.end, |m| m.end);
                    vec![Edit { start: cut_start, end: span.end, text: String::new() }]
                } else {
                    let arg_name = arg.span.slice(source);
                    let value_ident = kebab_to_camel(arg_name);
                    vec![Edit {
                        start: span.end,
                        end: span.end,
                        text: format!("=\"{value_ident}\""),
                    }]
                };
                out.push(Finding {
                    rule: RULE_V_BIND_STYLE,
                    message: if want_shorthand_val {
                        "Expected same-name shorthand.".to_string()
                    } else {
                        "Unexpected same-name shorthand.".to_string()
                    },
                    start: span.start,
                    end: span.end,
                    edits,
                });
            }
        }

        // 2. Check shorthand vs longform (`:` / `.` vs `v-bind:`).
        let is_dot_prop = dir_raw == ".";
        let is_short = dir_raw == ":" || is_dot_prop;
        if is_short != prefer_shorthand {
            let span = attr.span();
            let (message, edits) = if prefer_shorthand {
                (
                    "Unexpected 'v-bind' before ':'.",
                    vec![Edit {
                        start: attr.name.start,
                        end: attr.name.start + 6, // strip `v-bind`
                        text: String::new(),
                    }],
                )
            } else if is_dot_prop {
                let mut edits = vec![Edit {
                    start: attr.name.start,
                    end: attr.name.start + 1,
                    text: "v-bind:".to_string(),
                }];
                if !dir.modifiers.iter().any(|m| m.slice(source) == "prop") {
                    edits.push(Edit {
                        start: arg.span.end,
                        end: arg.span.end,
                        text: ".prop".to_string(),
                    });
                }
                ("Expected 'v-bind:' instead of '.'.", edits)
            } else {
                (
                    "Expected 'v-bind' before ':'.",
                    vec![Edit { start: span.start, end: span.start, text: "v-bind".to_string() }],
                )
            };
            out.push(Finding {
                rule: RULE_V_BIND_STYLE,
                message: message.to_string(),
                start: span.start,
                end: span.end,
                edits,
            });
        }
    }
}

fn kebab_to_camel(name: &str) -> String {
    if is_kebab_case(name) { camel_case(name) } else { name.to_string() }
}

fn is_same_name_bind(attr: &Attribute<'_>, arg_name: &str, source: &str) -> bool {
    let Some(val) = attr.value else {
        return true;
    };
    let allocator = Allocator::default();
    let Ok(expr) = parse_expression(&allocator, val.span.slice(source)) else {
        return false;
    };
    let Expression::Identifier(id) = unwrap_parens(&expr) else {
        return false;
    };
    kebab_to_camel(arg_name) == kebab_to_camel(id.name.as_str())
}

// ---------------------------------------------------------------------------
// `vue/v-on-style`
// ---------------------------------------------------------------------------

fn check_v_on_style(
    element: &Element<'_>,
    source: &str,
    options: VOnStyleOptions,
    out: &mut Vec<Finding>,
) {
    let prefer_shorthand = options.style == ShorthandLongform::Shorthand;
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "on" | "@") || dir.argument.is_none() {
            continue;
        }
        let is_short = dir_raw == "@";
        if is_short == prefer_shorthand {
            continue;
        }
        let span = attr.span();
        let (message, edits) = if prefer_shorthand {
            (
                "Expected '@' instead of 'v-on:'.",
                vec![Edit { start: span.start, end: span.start + 5, text: "@".to_string() }],
            )
        } else {
            (
                "Expected 'v-on:' instead of '@'.",
                vec![Edit { start: span.start, end: span.start + 1, text: "v-on:".to_string() }],
            )
        };
        out.push(Finding {
            rule: RULE_V_ON_STYLE,
            message: message.to_string(),
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/v-slot-style`
// ---------------------------------------------------------------------------

fn check_v_slot_style(
    element: &Element<'_>,
    source: &str,
    options: VSlotStyleOptions,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_raw = dir.name.slice(source);
        if !matches!(dir_raw, "slot" | "#") {
            continue;
        }

        // Strip trailing `.modifiers` that `oxc-htmlish-parser` keeps inside `dir.argument` for slots.
        let arg_span = dir.argument.and_then(|arg| {
            let arg_str = arg.span.slice(source);
            let search_from =
                if arg.dynamic { arg_str.find(']').map_or(arg_str.len(), |i| i + 1) } else { 0 };
            let end = arg_str[search_from..]
                .find('.')
                .map_or(arg.span.end, |rel| arg.span.start + u32::try_from(search_from + rel).unwrap_or(0));
            (end > arg.span.start).then_some((Span::new(arg.span.start, end), arg.dynamic))
        });

        let is_default = match arg_span {
            None => true,
            Some((s, dyn_flag)) => !dyn_flag && s.slice(source) == "default",
        };
        let expected = if is_default {
            if element.key == "template" { options.default_slot } else { options.at_component }
        } else {
            options.named
        };
        let actual_mode = if dir_raw == "#" {
            VSlotStyleMode::Shorthand
        } else if arg_span.is_none() {
            VSlotStyleMode::VSlot
        } else {
            VSlotStyleMode::Longform
        };
        if actual_mode == expected {
            continue;
        }

        let range_start = attr.name.start;
        let range_end = arg_span.map_or(dir.name.end, |(s, _)| s.end);
        let actual_text = &source[range_start as usize..range_end as usize];
        let arg_text = arg_span.map_or("default", |(s, _)| s.slice(source));

        let (message, replacement) = match expected {
            VSlotStyleMode::Shorthand => {
                (format!("Expected '#{arg_text}' instead of '{actual_text}'."), format!("#{arg_text}"))
            }
            VSlotStyleMode::Longform => (
                format!("Expected 'v-slot:{arg_text}' instead of '{actual_text}'."),
                format!("v-slot:{arg_text}"),
            ),
            VSlotStyleMode::VSlot => {
                (format!("Expected 'v-slot' instead of '{actual_text}'."), "v-slot".to_string())
            }
        };

        let span = attr.span();
        out.push(Finding {
            rule: RULE_V_SLOT_STYLE,
            message,
            start: span.start,
            end: span.end,
            edits: vec![Edit { start: range_start, end: range_end, text: replacement }],
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/v-on-event-hyphenation`
// ---------------------------------------------------------------------------

fn check_v_on_event_hyphenation(
    element: &Element<'_>,
    source: &str,
    options: &VOnEventHyphenationOptions,
    out: &mut Vec<Finding>,
) {
    let raw_tag = element.name.slice(source);
    if !is_custom_component(element, source) || options.ignore_tags.is_match(raw_tag) {
        return;
    }
    let use_hyphenated = options.style == AlwaysNever::Always;

    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        if !matches!(dir.name.slice(source), "on" | "@") {
            continue;
        }
        let Some(arg) = dir.argument else {
            continue;
        };
        if arg.dynamic {
            continue;
        }
        let name = arg.span.slice(source);
        if name.is_empty()
            || options.ignore.iter().any(|ig| name.contains(ig.as_str()))
            || (use_hyphenated && name.cow_to_ascii_lowercase() == name)
            || (!use_hyphenated && !name.contains('-'))
        {
            continue;
        }

        let key_text = attr.name.slice(source);
        let edits = if options.autofix && !name.contains('_') {
            let converted = if use_hyphenated { kebab_case(name) } else { camel_case(name) };
            vec![Edit { start: arg.span.start, end: arg.span.end, text: converted }]
        } else {
            Vec::new()
        };

        let span = attr.span();
        out.push(Finding {
            rule: RULE_V_ON_EVENT_HYPHENATION,
            message: if use_hyphenated {
                format!("v-on event '{key_text}' must be hyphenated.")
            } else {
                format!("v-on event '{key_text}' can't be hyphenated.")
            },
            start: span.start,
            end: span.end,
            edits,
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/slot-name-casing`
// ---------------------------------------------------------------------------

fn check_slot_name_casing(
    element: &Element<'_>,
    source: &str,
    casing: SlotNameCasingOption,
    out: &mut Vec<Finding>,
) {
    let Some(name_attr) = get_plain_attr(element, source, "name") else {
        return;
    };
    let Some(val) = name_attr.value else {
        return;
    };
    let name = val.span.slice(source);
    if name.is_empty() {
        return;
    }
    let valid = match casing {
        SlotNameCasingOption::CamelCase => is_camel_case(name),
        SlotNameCasingOption::KebabCase => is_kebab_case(name),
        SlotNameCasingOption::Singleword => name.bytes().all(|b| b.is_ascii_lowercase()),
    };
    if !valid {
        let span = name_attr.span();
        out.push(Finding {
            rule: RULE_SLOT_NAME_CASING,
            message: format!("Slot name \"{name}\" is not {}.", casing.as_str()),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// `vue/this-in-template`
// ---------------------------------------------------------------------------

fn check_this_in_element_directives(
    element: &Element<'_>,
    source: &str,
    mode: ThisInTemplateMode,
    scope_vars: &[Vec<String>],
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_name = dir.name.slice(source);
        // Check dynamic argument in `never` mode (ESLint's `always` skips `VDirectiveKey`).
        if mode == ThisInTemplateMode::Never
            && let Some(arg) = dir.argument
            && arg.dynamic
        {
            let raw_arg = arg.span.slice(source);
            if raw_arg.starts_with('[') && raw_arg.ends_with(']') && raw_arg.len() >= 2 {
                let inner = Span::new(arg.span.start + 1, arg.span.end - 1);
                check_this_in_expr(inner, source, mode, scope_vars, false, out);
            }
        }

        let Some(val) = attr.value else {
            continue;
        };
        match dir_name {
            "slot" | "#" => {}
            "for" => {
                if let Some((_, rhs)) = split_v_for_raw(val.span.slice(source)) {
                    let rhs_rel = rhs.as_ptr() as usize - val.span.slice(source).as_ptr() as usize;
                    let rhs_span = Span::new(
                        val.span.start + u32::try_from(rhs_rel).unwrap_or(0),
                        val.span.start + u32::try_from(rhs_rel + rhs.len()).unwrap_or(0),
                    );
                    check_this_in_expr(rhs_span, source, mode, scope_vars, false, out);
                }
            }
            "on" | "@" => {
                check_this_in_expr(val.span, source, mode, scope_vars, true, out);
            }
            _ => {
                check_this_in_expr(val.span, source, mode, scope_vars, false, out);
            }
        }
    }
}

fn check_this_in_expr(
    span: Span,
    source: &str,
    mode: ThisInTemplateMode,
    scope_vars: &[Vec<String>],
    is_event_handler: bool,
    out: &mut Vec<Finding>,
) {
    let raw = span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();

    let mut visitor = ThisVisitor {
        base,
        mode,
        template_vars: scope_vars,
        local_scopes: Vec::new(),
        out,
    };

    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        visitor.visit_expression(&expr);
    } else if is_event_handler {
        let parsed = Source::from_str(trimmed, SourceType::ts(), &allocator).parse_with_options(
            ParseOptions { allow_return_outside_function: true, ..ParseOptions::default() },
        );
        if parsed.diagnostics.is_empty() {
            visitor.visit_program(&parsed.program);
        }
    }
}

struct ThisVisitor<'a> {
    base: u32,
    mode: ThisInTemplateMode,
    template_vars: &'a [Vec<String>],
    local_scopes: Vec<FxHashSet<String>>,
    out: &'a mut Vec<Finding>,
}

impl ThisVisitor<'_> {
    fn in_template_scope(&self, name: &str) -> bool {
        self.template_vars.iter().any(|s| s.iter().any(|v| v == name))
    }

    fn in_local_scope(&self, name: &str) -> bool {
        self.local_scopes.iter().any(|s| s.contains(name))
    }

    fn can_drop_this_for_prop(&self, prop_name: &str) -> bool {
        if prop_name.is_empty()
            || self.in_template_scope(prop_name)
            || JS_RESERVED.contains(prop_name)
        {
            return false;
        }
        let bytes = prop_name.as_bytes();
        !bytes[0].is_ascii_digit()
            && bytes.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
    }
}

impl<'a> Visit<'a> for ThisVisitor<'_> {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if self.mode == ThisInTemplateMode::Never
            && let Expression::ThisExpression(this_expr) = &member.object
        {
            let prop_name = member.property.name.as_str();
            if self.can_drop_this_for_prop(prop_name) {
                self.out.push(Finding {
                    rule: RULE_THIS_IN_TEMPLATE,
                    message: "Unexpected usage of 'this'.".to_string(),
                    start: self.base + this_expr.span.start,
                    end: self.base + this_expr.span.end,
                    edits: vec![Edit {
                        start: self.base + member.span.start,
                        end: self.base + member.span.end,
                        text: prop_name.to_string(),
                    }],
                });
            }
            return;
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if self.mode == ThisInTemplateMode::Never
            && let Expression::ThisExpression(this_expr) = &member.object
            && let Expression::StringLiteral(lit) = unwrap_parens(&member.expression)
            && let Some(prop_name) = lit.value.as_str()
        {
            if self.can_drop_this_for_prop(prop_name) {
                self.out.push(Finding {
                    rule: RULE_THIS_IN_TEMPLATE,
                    message: "Unexpected usage of 'this'.".to_string(),
                    start: self.base + this_expr.span.start,
                    end: self.base + this_expr.span.end,
                    edits: vec![Edit {
                        start: self.base + member.span.start,
                        end: self.base + member.span.end,
                        text: prop_name.to_string(),
                    }],
                });
            }
            return;
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        if self.mode == ThisInTemplateMode::Always {
            let name = ident.name.as_str();
            if !self.in_template_scope(name)
                && !self.in_local_scope(name)
                && !JS_RESERVED.contains(name)
                && name != "$event"
            {
                let start = self.base + ident.span.start;
                let end = self.base + ident.span.end;
                self.out.push(Finding {
                    rule: RULE_THIS_IN_TEMPLATE,
                    message: "Expected 'this'.".to_string(),
                    start,
                    end,
                    edits: vec![Edit { start, end: start, text: "this.".to_string() }],
                });
            }
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        let mut scope = FxHashSet::default();
        let mut names = Vec::new();
        for param in &arrow.params.items {
            collect_pattern_names(&param.pattern, &mut names);
        }
        if let Some(rest) = &arrow.params.rest {
            collect_pattern_names(&rest.rest.argument, &mut names);
        }
        scope.extend(names);
        self.local_scopes.push(scope);
        walk::walk_arrow_function_expression(self, arrow);
        self.local_scopes.pop();
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let mut scope = FxHashSet::default();
        if let Some(id) = &func.id {
            scope.insert(id.name.as_str().to_string());
        }
        let mut names = Vec::new();
        for param in &func.params.items {
            collect_pattern_names(&param.pattern, &mut names);
        }
        if let Some(rest) = &func.params.rest {
            collect_pattern_names(&rest.rest.argument, &mut names);
        }
        scope.extend(names);
        self.local_scopes.push(scope);
        walk::walk_function(self, func, flags);
        self.local_scopes.pop();
    }

    fn visit_catch_clause(&mut self, catch: &CatchClause<'a>) {
        let mut scope = FxHashSet::default();
        if let Some(param) = &catch.param {
            let mut names = Vec::new();
            collect_pattern_names(&param.pattern, &mut names);
            scope.extend(names);
        }
        self.local_scopes.push(scope);
        walk::walk_catch_clause(self, catch);
        self.local_scopes.pop();
    }

    fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
        if let Some(scope) = self.local_scopes.last_mut() {
            let mut names = Vec::new();
            collect_pattern_names(&decl.id, &mut names);
            scope.extend(names);
        }
        walk::walk_variable_declarator(self, decl);
    }
}

fn collect_pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => out.push(id.name.as_str().to_string()),
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collect_pattern_names(&prop.value, out);
            }
            if let Some(rest) = &obj.rest {
                collect_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for el in &arr.elements {
                if let Some(pat) = el.as_binding_pattern() {
                    collect_pattern_names(pat, out);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assign) => collect_pattern_names(&assign.left, out),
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
                "slot" | "#" => extract_slot_binding_names(val.span.slice(source), &mut vars),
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
// `vue/prefer-true-attribute-shorthand`
// ---------------------------------------------------------------------------

fn check_prefer_true_shorthand(
    element: &Element<'_>,
    source: &str,
    options: &PreferTrueAttributeShorthandOptions,
    out: &mut Vec<Finding>,
) {
    if !is_custom_component(element, source) {
        return;
    }

    for attr in &element.attributes {
        let name = match &attr.kind {
            AttributeKind::Plain => Some(attr.name.slice(source)),
            AttributeKind::Vue(dir) => {
                if matches!(dir.name.slice(source), "bind" | ":" | "." | "model")
                    && let Some(arg) = dir.argument
                    && !arg.dynamic
                {
                    Some(arg.span.slice(source))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(name) = name else {
            continue;
        };
        let excepted = options.except.is_match(name);

        let is_plain_no_val = matches!(attr.kind, AttributeKind::Plain) && attr.value.is_none();
        let want_long = if options.style == AlwaysNever::Always { excepted } else { !excepted };

        if is_plain_no_val && want_long {
            let span = attr.span();
            out.push(Finding {
                rule: RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND,
                message: "Boolean prop with 'true' value should be written in long form."
                    .to_string(),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
            continue;
        }

        if let AttributeKind::Vue(dir) = &attr.kind
            && dir.name.slice(source) != "."
            && dir.modifiers.is_empty()
            && let Some(arg) = dir.argument
            && !arg.dynamic
            && let Some(val) = attr.value
            && !want_long
        {
            let allocator = Allocator::default();
            if let Ok(expr) = parse_expression(&allocator, val.span.slice(source))
                && matches!(unwrap_parens(&expr), Expression::BooleanLiteral(b) if b.value)
            {
                let span = attr.span();
                out.push(Finding {
                    rule: RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND,
                    message: "Boolean prop with 'true' value should be written in shorthand form."
                        .to_string(),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// `vue/prefer-v-model`
// ---------------------------------------------------------------------------

fn check_prefer_v_model(element: &Element<'_>, source: &str, out: &mut Vec<Finding>) {
    if !is_custom_component(element, source) {
        return;
    }

    let mut bind_dirs: Vec<(&Attribute<'_>, &str)> = Vec::new();
    let mut on_dirs: Vec<(&Attribute<'_>, &str)> = Vec::new();

    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        if !dir.modifiers.is_empty() {
            continue;
        }
        let Some(arg) = dir.argument else {
            continue;
        };
        if arg.dynamic {
            continue;
        }
        let arg_name = arg.span.slice(source);
        match dir.name.slice(source) {
            "bind" | ":" | "." => bind_dirs.push((attr, arg_name)),
            "on" | "@" => {
                if let Some(event_prop) = arg_name.strip_prefix("update:") {
                    on_dirs.push((attr, event_prop));
                }
            }
            _ => {}
        }
    }

    for (bind_attr, prop_name) in bind_dirs {
        let normalized_bind = camel_case(prop_name);
        let Some((on_attr, event_name)) =
            on_dirs.iter().copied().find(|(_, ep)| camel_case(ep) == normalized_bind)
        else {
            continue;
        };
        let (Some(bind_val), Some(on_val)) = (bind_attr.value, on_attr.value) else {
            continue;
        };
        let bind_raw = bind_val.span.slice(source).trim();
        let on_raw = on_val.span.slice(source).trim();
        if bind_raw.is_empty() || on_raw.is_empty() {
            continue;
        }
        if !is_mirror_assignment(bind_raw, on_raw) {
            continue;
        }
        let v_model_name = if normalized_bind == "modelValue" {
            "v-model".to_string()
        } else {
            format!("v-model:{prop_name}")
        };
        let span = bind_attr.span();
        out.push(Finding {
            rule: RULE_PREFER_V_MODEL,
            message: format!(
                "Prefer `{v_model_name}` over the `:{prop_name}`/`@update:{event_name}` pair."
            ),
            start: span.start,
            end: span.end,
            edits: Vec::new(),
        });
    }
}

fn is_mirror_assignment(bind_raw: &str, on_raw: &str) -> bool {
    let bind_alloc = Allocator::default();
    let Ok(bind_expr) = parse_expression(&bind_alloc, bind_raw) else {
        return false;
    };
    let bs = unwrap_parens(&bind_expr).span();
    let bind_text = &bind_raw[bs.start as usize..bs.end as usize];

    let on_alloc = Allocator::default();
    // Case 1: Arrow function `(param) => bar = param`
    if let Ok(on_expr) = parse_expression(&on_alloc, on_raw)
        && let Expression::ArrowFunctionExpression(arrow) = unwrap_parens(&on_expr)
    {
        if arrow.params.items.len() != 1 || arrow.params.rest.is_some() {
            return false;
        }
        let BindingPattern::BindingIdentifier(param_id) = &arrow.params.items[0].pattern else {
            return false;
        };
        let Some(body_expr) = arrow.get_expression() else {
            return false;
        };
        if let Expression::AssignmentExpression(assign) = unwrap_parens(body_expr)
            && assign.operator == AssignmentOperator::Assign
            && let Expression::Identifier(rhs_id) = unwrap_parens(&assign.right)
            && rhs_id.name == param_id.name
        {
            let ls = assign.left.span();
            return &on_raw[ls.start as usize..ls.end as usize] == bind_text;
        }
        return false;
    }

    // Case 2: Inline statement `bar = $event`
    let parsed = Source::from_str(on_raw, SourceType::ts(), &on_alloc).parse_with_options(
        ParseOptions { allow_return_outside_function: true, ..ParseOptions::default() },
    );
    if !parsed.diagnostics.is_empty() || parsed.program.body.len() != 1 {
        return false;
    }
    if let Statement::ExpressionStatement(expr_stmt) = &parsed.program.body[0]
        && let Expression::AssignmentExpression(assign) = unwrap_parens(&expr_stmt.expression)
        && assign.operator == AssignmentOperator::Assign
        && let Expression::Identifier(rhs_id) = unwrap_parens(&assign.right)
        && rhs_id.name == "$event"
    {
        let ls = assign.left.span();
        return &on_raw[ls.start as usize..ls.end as usize] == bind_text;
    }
    false
}
