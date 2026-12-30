//! Translates ESLint positional rule options into native `oxc_vue` configs
//! or fallback [`ConfigLintRuleOptions`].

use serde_json::{Map, Value};
use vize_shared_lib::config::ConfigLintRuleOptions;

use crate::rules;

enum OptionShape {
    /// ESLint `[value]` -> Vize `value`.
    SingleValue,
    /// ESLint `[first]` or `[first, { ... }]` -> Vize `first` (unless `object_only`) or `{ key: first, ... }`.
    FirstAndObject { key: &'static str, object_only: bool },
}

fn option_shape(vize_rule: &str) -> Option<OptionShape> {
    use OptionShape::{FirstAndObject, SingleValue};
    match vize_rule {
        "vue/no-mutating-props"
        | "vue/no-undef-directives"
        | "vue/no-undef-properties"
        | "vue/no-unsupported-features"
        | "vue/no-unused-components"
        | "vue/no-unused-properties"
        | "vue/no-unused-vars"
        | "vue/require-component-registration" => Some(SingleValue),
        "script/custom-event-name-casing" => {
            Some(FirstAndObject { key: "casing", object_only: true })
        }
        _ => None,
    }
}

/// Whether `rule` accepts configuration options through `oxc_vue`.
pub fn supports_options(rule: &str) -> bool {
    rules::supports_native_options(rule) || option_shape(rule).is_some()
}

/// Translate one rule's ESLint options array into the JSON value expected under
/// `vize_rule` in [`ConfigLintRuleOptions`]. Returns `Ok(None)` when the option
/// selects Vize's built-in default without needing an override entry.
fn translate_rule_options(vize_rule: &str, raw: &[Value]) -> Result<Option<Value>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    let Some(shape) = option_shape(vize_rule) else {
        return Err("This rule does not accept configuration options.".to_string());
    };
    match shape {
        OptionShape::SingleValue => {
            if raw.len() > 1 {
                return Err(format!("Expected at most 1 option, received {}.", raw.len()));
            }
            Ok(Some(raw[0].clone()))
        }
        OptionShape::FirstAndObject { key, object_only } => match raw {
            [first] => {
                if object_only {
                    if first.is_object() {
                        Ok(Some(first.clone()))
                    } else {
                        let mut map = Map::new();
                        map.insert(key.to_string(), first.clone());
                        Ok(Some(Value::Object(map)))
                    }
                } else {
                    Ok(Some(first.clone()))
                }
            }
            [first, Value::Object(rest)] => {
                let mut map = rest.clone();
                map.insert(key.to_string(), first.clone());
                Ok(Some(Value::Object(map)))
            }
            [_, _] => Err("Expected the second option to be an object.".to_string()),
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        },
    }
}

/// Validate a single rule's ESLint options against its typed schema.
///
/// # Errors
///
/// Returns an error string when the rule does not accept options or the options fail schema validation.
pub fn validate_options(rule: &str, raw: &[Value]) -> Result<(), String> {
    if rules::is_native_rule(rule) {
        return rules::validate_native_options(rule, raw);
    }
    let Some(translated) = translate_rule_options(rule, raw)? else {
        return Ok(());
    };
    let mut map = Map::new();
    map.insert(rule.to_string(), translated);
    serde_json::from_value::<ConfigLintRuleOptions>(Value::Object(map))
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Build a [`ConfigLintRuleOptions`] for all configured Vize rules.
///
/// # Errors
///
/// Returns an error string when any rule option fails translation or schema deserialization.
pub fn build_config_options(
    rule_options: &[(String, Vec<Value>)],
) -> Result<ConfigLintRuleOptions, String> {
    let mut map = Map::new();
    for (vize_rule, raw) in rule_options {
        if let Some(translated) = translate_rule_options(vize_rule, raw)? {
            map.insert(vize_rule.clone(), translated);
        }
    }
    if map.is_empty() {
        return Ok(ConfigLintRuleOptions::default());
    }
    serde_json::from_value::<ConfigLintRuleOptions>(Value::Object(map))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::validate_options;

    #[test]
    fn translates_eslint_positional_options_for_vize() {
        assert!(
            validate_options(
                "vue/attribute-hyphenation",
                &[json!("never"), json!({ "ignore": ["customProp"] })]
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/component-name-in-template-casing",
                &[json!("kebab-case"), json!({ "registeredComponentsOnly": false })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/v-on-handler-style",
                &[json!(["method", "inline"]), json!({ "ignoreIncludesComment": true })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/v-bind-style",
                &[json!("longform"), json!({ "sameNameShorthand": "always" })],
            )
            .is_ok()
        );
        assert!(validate_options("vue/quote-props", &[json!("always")]).is_ok());
        assert!(validate_options("vue/quote-props", &[json!("as-needed")]).is_ok());
        assert!(
            validate_options("vue/sort-keys", &[json!("desc"), json!({ "natural": true })]).is_ok()
        );
        assert!(validate_options("vue/no-restricted-class", &[json!("foo"), json!("bar")]).is_ok());
        assert!(
            validate_options(
                "vue/attribute-order",
                &[json!({ "order": ["EVENTS", "OTHER_ATTR"], "alphabetical": true })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/match-component-file-name",
                &[json!({ "extensions": ["vue", "jsx"], "shouldMatchCase": true })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/sfc-element-order",
                &[json!({ "order": ["script", "template", "style"] })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/require-component-registration",
                &[json!({ "ignorePatterns": ["^C[A-Z]"] })],
            )
            .is_ok()
        );
    }

    #[test]
    fn html_self_closing_fills_eslint_defaults_for_omitted_keys() {
        let parsed = crate::rules::html_style_rules::HtmlSelfClosingOptions::from_raw(&[
            json!({ "svg": "never" }),
        ])
        .unwrap();
        assert_eq!(
            parsed.html.void_elements,
            crate::rules::html_style_rules::SelfClosingMode::Never
        );
        assert_eq!(parsed.html.normal, crate::rules::html_style_rules::SelfClosingMode::Always);
        assert_eq!(parsed.html.component, crate::rules::html_style_rules::SelfClosingMode::Always);
        assert_eq!(parsed.svg, crate::rules::html_style_rules::SelfClosingMode::Never);
    }

    #[test]
    fn rejects_unknown_or_unsupported_options() {
        assert!(validate_options("vue/require-v-for-key", &[json!({})]).is_err());
        assert!(validate_options("vue/html-quotes", &[json!("backtick")]).is_err());
    }
}
