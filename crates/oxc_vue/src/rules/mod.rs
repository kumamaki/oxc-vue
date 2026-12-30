//! Native `oxc_vue` template & SFC rules.

pub mod no_deprecated_html_elements;
pub mod no_dollar_el;
pub mod no_parsing_error;
pub mod no_v_model_argument;
pub mod prefer_define_options;
pub mod require_name_property;
pub mod restricted_component_names;
pub mod static_class_names_order;
pub mod v_for_delimiter_style;
pub mod valid_attribute_name;
pub mod valid_directives;
pub mod valid_template_root;
pub mod valid_v_bind_sync;
pub mod valid_v_for;
pub mod valid_v_on;

use oxc_allocator::Allocator;
use serde_json::Value;

use crate::{
    Finding, html_errors::NoParsingErrorOptions, sfc::SfcDocument, suppressions::SuppressionMap,
};
use no_deprecated_html_elements::NoDeprecatedHtmlElementsOptions;
use require_name_property::RequireNamePropertyOptions;
use restricted_component_names::RestrictedComponentNamesOptions;
use v_for_delimiter_style::VForDelimiterStyle;
use valid_directives::{
    RULE_VALID_V_BIND, RULE_VALID_V_CLOAK, RULE_VALID_V_ELSE, RULE_VALID_V_ELSE_IF,
    RULE_VALID_V_HTML, RULE_VALID_V_IF, RULE_VALID_V_IS, RULE_VALID_V_MEMO, RULE_VALID_V_ONCE,
    RULE_VALID_V_PRE, RULE_VALID_V_SHOW, RULE_VALID_V_TEXT, ValidDirectiveFlags,
};
use valid_v_for::ValidVForOptions;
use valid_v_on::ValidVOnOptions;

/// Returns `true` when `rule` is implemented natively in `oxc_vue`.
pub fn is_native_rule(rule: &str) -> bool {
    matches!(
        rule,
        no_deprecated_html_elements::RULE_NAME
            | no_dollar_el::RULE_NAME
            | no_parsing_error::RULE_NAME
            | no_v_model_argument::RULE_NAME
            | prefer_define_options::RULE_NAME
            | require_name_property::RULE_NAME
            | restricted_component_names::RULE_NAME
            | static_class_names_order::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | valid_attribute_name::RULE_NAME
            | valid_template_root::RULE_NAME
            | valid_v_bind_sync::RULE_NAME
            | valid_v_for::RULE_NAME
            | valid_v_on::RULE_NAME
            | RULE_VALID_V_CLOAK
            | RULE_VALID_V_ONCE
            | RULE_VALID_V_PRE
            | RULE_VALID_V_HTML
            | RULE_VALID_V_TEXT
            | RULE_VALID_V_SHOW
            | RULE_VALID_V_IF
            | RULE_VALID_V_ELSE_IF
            | RULE_VALID_V_ELSE
            | RULE_VALID_V_IS
            | RULE_VALID_V_MEMO
            | RULE_VALID_V_BIND
    )
}

/// Returns `true` when a native `oxc_vue` rule accepts configuration options.
pub fn supports_native_options(rule: &str) -> bool {
    matches!(
        rule,
        no_deprecated_html_elements::RULE_NAME
            | no_parsing_error::RULE_NAME
            | require_name_property::RULE_NAME
            | restricted_component_names::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | valid_v_for::RULE_NAME
            | valid_v_on::RULE_NAME
    )
}

/// Validate a native `oxc_vue` rule's ESLint options array.
///
/// # Errors
///
/// Returns an error string when the rule rejects options or deserialization fails.
pub fn validate_native_options(rule: &str, raw: &[Value]) -> Result<(), String> {
    if raw.is_empty() {
        return Ok(());
    }
    match rule {
        no_deprecated_html_elements::RULE_NAME => {
            NoDeprecatedHtmlElementsOptions::from_raw(raw).map(|_| ())
        }
        no_parsing_error::RULE_NAME => parse_no_parsing_error_options(raw).map(|_| ()),
        require_name_property::RULE_NAME => RequireNamePropertyOptions::from_raw(raw).map(|_| ()),
        restricted_component_names::RULE_NAME => {
            RestrictedComponentNamesOptions::from_raw(raw).map(|_| ())
        }
        v_for_delimiter_style::RULE_NAME => parse_v_for_delimiter_style_options(raw).map(|_| ()),
        valid_v_for::RULE_NAME => ValidVForOptions::from_raw(raw).map(|_| ()),
        valid_v_on::RULE_NAME => ValidVOnOptions::from_raw(raw).map(|_| ()),
        _ => Err("This rule does not accept configuration options.".to_string()),
    }
}

/// Configured native rules to execute on each `.vue` SFC (and applicable JS/TS modules).
#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "one enable bit per native rule without options")]
pub struct NativeRuleSet {
    pub no_deprecated_html_elements: Option<NoDeprecatedHtmlElementsOptions>,
    pub no_dollar_el: bool,
    pub no_parsing_error: Option<NoParsingErrorOptions>,
    pub no_v_model_argument: bool,
    pub prefer_define_options: bool,
    pub require_name_property: Option<RequireNamePropertyOptions>,
    pub restricted_component_names: Option<RestrictedComponentNamesOptions>,
    pub static_class_names_order: bool,
    pub v_for_delimiter_style: Option<VForDelimiterStyle>,
    pub valid_attribute_name: bool,
    pub valid_directives: ValidDirectiveFlags,
    pub valid_template_root: bool,
    pub valid_v_bind_sync: bool,
    pub valid_v_for: Option<ValidVForOptions>,
    pub valid_v_on: Option<ValidVOnOptions>,
}

impl NativeRuleSet {
    /// Build a configured native rule set from enabled rule names and their ESLint options.
    ///
    /// # Errors
    ///
    /// Returns an error string if any enabled native rule's options fail schema validation.
    pub fn build(rules: &[String], rule_options: &[(String, Vec<Value>)]) -> Result<Self, String> {
        let mut set = Self::default();
        for rule in rules {
            match rule.as_str() {
                no_deprecated_html_elements::RULE_NAME => {
                    let opts = find_options(rule_options, no_deprecated_html_elements::RULE_NAME)
                        .map(NoDeprecatedHtmlElementsOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_deprecated_html_elements = Some(opts);
                }
                no_dollar_el::RULE_NAME => set.no_dollar_el = true,
                no_parsing_error::RULE_NAME => {
                    let opts = find_options(rule_options, no_parsing_error::RULE_NAME)
                        .map(parse_no_parsing_error_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_parsing_error = Some(opts);
                }
                no_v_model_argument::RULE_NAME => set.no_v_model_argument = true,
                prefer_define_options::RULE_NAME => set.prefer_define_options = true,
                require_name_property::RULE_NAME => {
                    let opts = find_options(rule_options, require_name_property::RULE_NAME)
                        .map(RequireNamePropertyOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.require_name_property = Some(opts);
                }
                restricted_component_names::RULE_NAME => {
                    let opts = find_options(rule_options, restricted_component_names::RULE_NAME)
                        .map(RestrictedComponentNamesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.restricted_component_names = Some(opts);
                }
                static_class_names_order::RULE_NAME => set.static_class_names_order = true,
                v_for_delimiter_style::RULE_NAME => {
                    let opts = find_options(rule_options, v_for_delimiter_style::RULE_NAME)
                        .map(parse_v_for_delimiter_style_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.v_for_delimiter_style = Some(opts);
                }
                valid_attribute_name::RULE_NAME => set.valid_attribute_name = true,
                valid_template_root::RULE_NAME => set.valid_template_root = true,
                valid_v_bind_sync::RULE_NAME => set.valid_v_bind_sync = true,
                valid_v_for::RULE_NAME => {
                    let opts = find_options(rule_options, valid_v_for::RULE_NAME)
                        .map(ValidVForOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.valid_v_for = Some(opts);
                }
                valid_v_on::RULE_NAME => {
                    let opts = find_options(rule_options, valid_v_on::RULE_NAME)
                        .map(ValidVOnOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.valid_v_on = Some(opts);
                }
                RULE_VALID_V_CLOAK => set.valid_directives.valid_v_cloak = true,
                RULE_VALID_V_ONCE => set.valid_directives.valid_v_once = true,
                RULE_VALID_V_PRE => set.valid_directives.valid_v_pre = true,
                RULE_VALID_V_HTML => set.valid_directives.valid_v_html = true,
                RULE_VALID_V_TEXT => set.valid_directives.valid_v_text = true,
                RULE_VALID_V_SHOW => set.valid_directives.valid_v_show = true,
                RULE_VALID_V_IF => set.valid_directives.valid_v_if = true,
                RULE_VALID_V_ELSE_IF => set.valid_directives.valid_v_else_if = true,
                RULE_VALID_V_ELSE => set.valid_directives.valid_v_else = true,
                RULE_VALID_V_IS => set.valid_directives.valid_v_is = true,
                RULE_VALID_V_MEMO => set.valid_directives.valid_v_memo = true,
                RULE_VALID_V_BIND => set.valid_directives.valid_v_bind = true,
                _ => {}
            }
        }
        Ok(set)
    }

    pub const fn is_empty(&self) -> bool {
        self.no_deprecated_html_elements.is_none()
            && !self.no_dollar_el
            && self.no_parsing_error.is_none()
            && !self.no_v_model_argument
            && !self.prefer_define_options
            && self.require_name_property.is_none()
            && self.restricted_component_names.is_none()
            && !self.static_class_names_order
            && self.v_for_delimiter_style.is_none()
            && !self.valid_attribute_name
            && !self.valid_directives.any_enabled()
            && !self.valid_template_root
            && !self.valid_v_bind_sync
            && self.valid_v_for.is_none()
            && self.valid_v_on.is_none()
    }
}

/// Run all enabled native `oxc_vue` rules on a single `.vue` source file.
pub fn run_native_sfc_rules(source: &str, rule_set: &NativeRuleSet, out: &mut Vec<Finding>) {
    if rule_set.is_empty() {
        return;
    }

    let allocator = Allocator::default();
    let doc = SfcDocument::parse(&allocator, source);
    let mut findings = Vec::new();

    if let Some(options) = &rule_set.no_deprecated_html_elements {
        no_deprecated_html_elements::check(&doc, options, &mut findings);
    }
    if rule_set.no_dollar_el {
        no_dollar_el::check_sfc(&doc, &mut findings);
    }
    if let Some(options) = &rule_set.no_parsing_error {
        no_parsing_error::check(&doc, options, &mut findings);
    }
    if rule_set.no_v_model_argument {
        no_v_model_argument::check(&doc, &mut findings);
    }
    if rule_set.prefer_define_options {
        prefer_define_options::check(&doc, &mut findings);
    }
    if let Some(options) = rule_set.require_name_property {
        require_name_property::check_sfc(&doc, options, &mut findings);
    }
    if let Some(options) = &rule_set.restricted_component_names {
        restricted_component_names::check(&doc, options, &mut findings);
    }
    if rule_set.static_class_names_order {
        static_class_names_order::check(&doc, &mut findings);
    }
    if let Some(style) = rule_set.v_for_delimiter_style {
        v_for_delimiter_style::check(&doc, style, &mut findings);
    }
    if rule_set.valid_attribute_name {
        valid_attribute_name::check(&doc, &mut findings);
    }
    if rule_set.valid_directives.any_enabled() {
        valid_directives::check(&doc, rule_set.valid_directives, &mut findings);
    }
    if rule_set.valid_template_root {
        valid_template_root::check(&doc, &mut findings);
    }
    if rule_set.valid_v_bind_sync {
        valid_v_bind_sync::check(&doc, &mut findings);
    }
    if let Some(options) = rule_set.valid_v_for {
        valid_v_for::check(&doc, options, &mut findings);
    }
    if let Some(options) = &rule_set.valid_v_on {
        valid_v_on::check(&doc, options, &mut findings);
    }

    if !findings.is_empty()
        && let Some(suppressions) = SuppressionMap::parse(source)
    {
        suppressions.retain(&mut findings);
    }

    out.extend(findings);
}

/// Run enabled native `oxc_vue` rules that also apply to standalone `.js`/`.ts` modules.
pub fn run_native_module_rules(
    source: &str,
    filename: &str,
    rule_set: &NativeRuleSet,
    out: &mut Vec<Finding>,
) {
    if rule_set.require_name_property.is_some() {
        require_name_property::check_module(source, filename, out);
    }
}

fn find_options<'a>(rule_options: &'a [(String, Vec<Value>)], rule: &str) -> Option<&'a [Value]> {
    rule_options.iter().find_map(|(name, raw)| (name == rule).then_some(raw.as_slice()))
}

fn parse_no_parsing_error_options(raw: &[Value]) -> Result<NoParsingErrorOptions, String> {
    if raw.is_empty() {
        return Ok(NoParsingErrorOptions::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value::<NoParsingErrorOptions>(raw[0].clone())
        .map_err(|error| error.to_string())
}

fn parse_v_for_delimiter_style_options(raw: &[Value]) -> Result<VForDelimiterStyle, String> {
    if raw.is_empty() {
        return Ok(VForDelimiterStyle::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value::<VForDelimiterStyle>(raw[0].clone()).map_err(|error| error.to_string())
}
