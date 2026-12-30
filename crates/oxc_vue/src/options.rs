//! ESLint positional rule option validation for native `oxc_vue` rules.

use serde_json::Value;

use crate::rules;

/// Whether `rule` accepts configuration options through `oxc_vue`.
pub fn supports_options(rule: &str) -> bool {
    rules::supports_native_options(rule)
}

/// Validate a single rule's ESLint options against its typed schema.
///
/// # Errors
///
/// Returns an error string when the rule does not accept options or the options fail schema validation.
pub fn validate_options(rule: &str, raw: &[Value]) -> Result<(), String> {
    rules::validate_native_options(rule, raw)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::validate_options;

    #[test]
    fn validates_eslint_positional_options() {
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
                "vue/attributes-order",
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
                "vue/block-order",
                &[json!({ "order": ["script", "template", "style"] })],
            )
            .is_ok()
        );
        assert!(
            validate_options(
                "vue/no-undef-components",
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
