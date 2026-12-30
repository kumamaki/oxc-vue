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
    /// ESLint `[...]` -> Vize `[...]` directly (tuple or variadic restriction list).
    ArrayDirect,
    /// `vue/html-self-closing`: fills eslint-plugin-vue defaults (`html.void = "never"`, `html.normal = "always"`).
    HtmlSelfClosing,
    /// `vue/quote-props`: `"always"` is Vize's default; `"as-needed"` maps to Vize's `"as-needed"`.
    QuoteProps,
}

fn option_shape(vize_rule: &str) -> Option<OptionShape> {
    use OptionShape::{ArrayDirect, FirstAndObject, HtmlSelfClosing, QuoteProps, SingleValue};
    match vize_rule {
        "vue/attribute-order"
        | "vue/block-lang"
        | "vue/component-api-style"
        | "script/component-options-name-casing"
        | "script/define-macros-order"
        | "vue/enforce-style-attribute"
        | "vue/html-button-has-type"
        | "vue/match-component-file-name"
        | "vue/max-lines-per-block"
        | "vue/max-template-depth"
        | "vue/multi-word-component-names"
        | "vue/mustache-interpolation-spacing"
        | "vue/no-bare-strings-in-template"
        | "script/no-boolean-default"
        | "vue/no-child-content"
        | "vue/no-deprecated-slot-attribute"
        | "vue/no-duplicate-attributes"
        | "vue/no-irregular-whitespace"
        | "vue/no-lone-template"
        | "vue/no-multiple-template-root"
        | "vue/no-mutating-props"
        | "script/no-potential-component-option-typo"
        | "vue/no-static-inline-styles"
        | "vue/no-undef-directives"
        | "vue/no-undef-properties"
        | "vue/no-unsupported-features"
        | "vue/no-unused-components"
        | "vue/no-unused-properties"
        | "vue/no-unused-vars"
        | "vue/no-v-html"
        | "script/order-in-components"
        | "vue/require-component-registration"
        | "vue/require-name-property"
        | "vue/require-toggle-inside-transition"
        | "vue/sfc-element-order"
        | "vue/slot-name-casing"
        | "vue/this-in-template"
        | "vue/v-on-style"
        | "vue/v-slot-style"
        | "vue/valid-v-on"
        | "vue/valid-v-slot" => Some(SingleValue),
        "vue/attribute-hyphenation"
        | "vue/html-quotes"
        | "vue/prefer-true-attribute-shorthand"
        | "vue/v-on-event-hyphenation"
        | "vue/v-on-handler-style" => Some(FirstAndObject { key: "style", object_only: false }),
        "vue/component-name-in-template-casing" | "script/custom-event-name-casing" => {
            Some(FirstAndObject { key: "casing", object_only: true })
        }
        "vue/sort-keys" => Some(FirstAndObject { key: "order", object_only: true }),
        "vue/v-bind-style"
        | "vue/no-restricted-block"
        | "vue/no-restricted-call-after-await"
        | "vue/no-restricted-class"
        | "vue/no-restricted-component-names"
        | "vue/no-restricted-component-options"
        | "vue/no-restricted-custom-event"
        | "vue/no-restricted-html-elements"
        | "vue/no-restricted-props"
        | "vue/no-restricted-static-attribute"
        | "vue/no-restricted-syntax"
        | "vue/no-restricted-v-bind"
        | "vue/no-restricted-v-on" => Some(ArrayDirect),
        "vue/html-self-closing" => Some(HtmlSelfClosing),
        "vue/quote-props" => Some(QuoteProps),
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
        OptionShape::ArrayDirect => Ok(Some(Value::Array(raw.to_vec()))),
        OptionShape::HtmlSelfClosing => {
            if raw.len() > 1 {
                return Err(format!("Expected at most 1 option, received {}.", raw.len()));
            }
            let Some(input) = raw[0].as_object() else {
                return Err("Expected an options object for vue/html-self-closing.".to_string());
            };
            let mut out = input.clone();
            let mut html = match out.remove("html") {
                Some(Value::Object(map)) => map,
                Some(_) => {
                    return Err("Expected `html` option to be an object.".to_string());
                }
                None => Map::new(),
            };
            html.entry("void").or_insert_with(|| Value::String("never".to_string()));
            html.entry("normal").or_insert_with(|| Value::String("always".to_string()));
            html.entry("component").or_insert_with(|| Value::String("always".to_string()));
            out.insert("html".to_string(), Value::Object(html));
            Ok(Some(Value::Object(out)))
        }
        OptionShape::QuoteProps => match raw {
            [Value::String(mode)] if mode == "always" => Ok(None),
            [Value::String(mode)] if mode == "as-needed" => Ok(Some(Value::String(mode.clone()))),
            _ => Err(
                "Only \"always\" and \"as-needed\" are currently supported for vue/quote-props."
                    .to_string(),
            ),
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

    use super::{build_config_options, validate_options};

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
        let options = build_config_options(&[(
            "vue/html-self-closing".to_string(),
            vec![json!({ "svg": "never" })],
        )])
        .unwrap();
        let parsed = options.html_self_closing().unwrap();
        assert_eq!(parsed.html.void_elements, vize_shared_lib::config::HtmlSelfClosingStyle::Never);
        assert_eq!(parsed.html.normal, vize_shared_lib::config::HtmlSelfClosingStyle::Always);
        assert_eq!(parsed.html.component, vize_shared_lib::config::HtmlSelfClosingStyle::Always);
        assert_eq!(parsed.svg, vize_shared_lib::config::HtmlSelfClosingStyle::Never);
    }

    #[test]
    fn rejects_unknown_or_unsupported_options() {
        assert!(validate_options("vue/require-v-for-key", &[json!({})]).is_err());
        assert!(validate_options("vue/html-quotes", &[json!("backtick")]).is_err());
    }
}
