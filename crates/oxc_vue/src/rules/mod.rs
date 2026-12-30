//! Native `oxc_vue` template & SFC rules.

pub mod no_parsing_error;
pub mod v_for_delimiter_style;
pub mod valid_v_bind_sync;

use oxc_allocator::Allocator;
use serde_json::Value;

use crate::{
    Finding, html_errors::NoParsingErrorOptions, sfc::SfcDocument, suppressions::SuppressionMap,
};
use v_for_delimiter_style::VForDelimiterStyle;

/// Returns `true` when `rule` is implemented natively in `oxc_vue`.
pub fn is_native_rule(rule: &str) -> bool {
    matches!(
        rule,
        no_parsing_error::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | valid_v_bind_sync::RULE_NAME
    )
}

/// Returns `true` when a native `oxc_vue` rule accepts configuration options.
pub fn supports_native_options(rule: &str) -> bool {
    matches!(rule, no_parsing_error::RULE_NAME | v_for_delimiter_style::RULE_NAME)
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
        no_parsing_error::RULE_NAME => parse_no_parsing_error_options(raw).map(|_| ()),
        v_for_delimiter_style::RULE_NAME => parse_v_for_delimiter_style_options(raw).map(|_| ()),
        _ => Err("This rule does not accept configuration options.".to_string()),
    }
}

/// Configured native rules to execute on each `.vue` SFC.
#[derive(Debug, Default)]
pub struct NativeRuleSet {
    pub no_parsing_error: Option<NoParsingErrorOptions>,
    pub v_for_delimiter_style: Option<VForDelimiterStyle>,
    pub valid_v_bind_sync: bool,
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
                no_parsing_error::RULE_NAME => {
                    let opts = find_options(rule_options, no_parsing_error::RULE_NAME)
                        .map(parse_no_parsing_error_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_parsing_error = Some(opts);
                }
                v_for_delimiter_style::RULE_NAME => {
                    let opts = find_options(rule_options, v_for_delimiter_style::RULE_NAME)
                        .map(parse_v_for_delimiter_style_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.v_for_delimiter_style = Some(opts);
                }
                valid_v_bind_sync::RULE_NAME => {
                    set.valid_v_bind_sync = true;
                }
                _ => {}
            }
        }
        Ok(set)
    }

    pub const fn is_empty(&self) -> bool {
        self.no_parsing_error.is_none()
            && self.v_for_delimiter_style.is_none()
            && !self.valid_v_bind_sync
    }
}

/// Run all enabled native `oxc_vue` rules on a single `.vue` source file.
pub fn run_native_rules(source: &str, rule_set: &NativeRuleSet, out: &mut Vec<Finding>) {
    if rule_set.is_empty() {
        return;
    }

    let allocator = Allocator::default();
    let doc = SfcDocument::parse(&allocator, source);
    let mut findings = Vec::new();

    if let Some(options) = &rule_set.no_parsing_error {
        no_parsing_error::check(&doc, options, &mut findings);
    }
    if let Some(style) = rule_set.v_for_delimiter_style {
        v_for_delimiter_style::check(&doc, style, &mut findings);
    }
    if rule_set.valid_v_bind_sync {
        valid_v_bind_sync::check(&doc, &mut findings);
    }

    if !findings.is_empty()
        && let Some(suppressions) = SuppressionMap::parse(source)
    {
        suppressions.retain(&mut findings);
    }

    out.extend(findings);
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
