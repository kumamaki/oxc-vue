//! Native Vue Single-File Component and template linter for Oxc.
//!
//! Runs directly on `oxc-htmlish-parser` (`Dialect::Vue`) and `oxc_parser`.

pub mod casing;
pub mod config_schemas;
pub mod expr;
pub mod html_entities;
pub mod html_errors;
pub mod options;
pub mod regex_match;
pub mod rules;
pub mod sfc;
pub mod suppressions;
pub mod tags;

use serde_json::Value;

use rules::NativeRuleSet;

/// A report on a `.vue` file, with byte offsets into the whole file.
#[derive(Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub message: String,
    pub start: u32,
    pub end: u32,
    /// Replacements which together fix the report. Empty if the rule has no fix for it.
    pub edits: Vec<Edit>,
}

#[derive(Debug)]
pub struct Edit {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

pub struct VueLinter {
    rules: NativeRuleSet,
}

impl VueLinter {
    /// `rules` are full canonical names, such as `vue/require-v-for-key`.
    /// `rule_options` are `(rule_name, eslint_options_array)` pairs for
    /// rules configured with non-default options.
    ///
    /// # Panics
    ///
    /// Panics if `rule_options` contains invalid options that were not validated at config load.
    pub fn new(rules: &[String], rule_options: &[(String, Vec<Value>)]) -> Self {
        let rules = NativeRuleSet::build(rules, rule_options)
            .expect("Vue rule options should be validated at config load");
        Self { rules }
    }

    pub fn lint(&self, source: &str, filename: &str) -> Vec<Finding> {
        if self.rules.is_empty() {
            return Vec::new();
        }
        let is_vue = std::path::Path::new(filename)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vue"));
        let mut findings = Vec::new();
        if is_vue {
            rules::run_native_sfc_rules(source, filename, &self.rules, &mut findings);
        } else {
            rules::run_native_module_rules(source, filename, &self.rules, &mut findings);
        }
        findings
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{VueLinter, options};

    #[test]
    fn native_rules_run_and_honor_disable_comments() {
        let linter = VueLinter::new(
            &[
                "vue/no-parsing-error".to_string(),
                "vue/v-for-delimiter-style".to_string(),
                "vue/valid-v-bind-sync".to_string(),
            ],
            &[("vue/v-for-delimiter-style".to_string(), vec![json!("of")])],
        );

        let sfc = r#"<template>
  <!-- eslint-disable-next-line vue/v-for-delimiter-style -->
  <div v-for="a in xs" />
  <div v-for="b in ys" />
  <div :foo.sync="bar" />
</template>"#;
        let findings = linter.lint(sfc, "App.vue");
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].rule, "vue/v-for-delimiter-style");
        assert_eq!(findings[0].edits.len(), 1);
        assert_eq!(findings[0].edits[0].text, "of");
        assert_eq!(findings[1].rule, "vue/valid-v-bind-sync");
    }

    #[test]
    fn invalid_attribute_name_does_not_suppress_earlier_tag_whitespace_error() {
        let linter = VueLinter::new(&["vue/no-parsing-error".to_string()], &[]);
        let sfc = r#"<template><div a="1"b="2"></div><div c"d="1"></div></template>"#;
        let findings = linter.lint(sfc, "App.vue");
        let messages: Vec<&str> = findings.iter().map(|f| f.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.contains("missing-whitespace-between-attributes")),
            "expected missing-whitespace-between-attributes in {messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("unexpected-character-in-attribute-name")),
            "expected unexpected-character-in-attribute-name in {messages:?}"
        );
    }

    #[test]
    fn fallback_block_scanner_skips_template_literals_inside_script_blocks() {
        let linter = VueLinter::new(&["vue/no-parsing-error".to_string()], &[]);
        let sfc = r#"<script>const html = "<template><"</script>"#;
        assert!(linter.lint(sfc, "ScriptOnly.vue").is_empty());
    }

    #[test]
    fn handles_unclosed_template_and_unclosed_child_before_template_close() {
        let parse_linter = VueLinter::new(&["vue/no-parsing-error".to_string()], &[]);
        let findings = parse_linter.lint("<template><", "Unclosed.vue");
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("eof-before-tag-name"));

        let sync_linter = VueLinter::new(&["vue/valid-v-bind-sync".to_string()], &[]);
        let findings = sync_linter.lint(
            r#"<template><tr v-on:is="myRow" :some-prop.sync="val"></template>"#,
            "UnclosedTr.vue",
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "vue/valid-v-bind-sync");
    }

    #[test]
    fn no_dollar_el_catches_assignment_destructuring_and_skips_plain_js() {
        let linter = VueLinter::new(&["vue/no-dollar-el".to_string()], &[]);
        let sfc = r"<script>
export default {
  mounted() {
    ;({ ['$el']: this.root } = this)
  }
}
</script>";
        let findings = linter.lint(sfc, "App.vue");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "vue/no-dollar-el");

        let js = "export default defineComponent({ mounted() { this.$el.focus() } })";
        assert!(linter.lint(js, "App.js").is_empty());
    }

    #[test]
    fn static_class_names_order_sorts_and_emits_quoted_fix() {
        let linter = VueLinter::new(&["vue/static-class-names-order".to_string()], &[]);
        let sfc = r#"<template><div class="b a" /></template>"#;
        let findings = linter.lint(sfc, "App.vue");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].edits.len(), 1);
        assert_eq!(findings[0].edits[0].text, "\"a b\"");
    }

    #[test]
    fn native_options_validate_schema() {
        assert!(options::validate_options("vue/v-for-delimiter-style", &[json!("of")]).is_ok());
        assert!(options::validate_options("vue/v-for-delimiter-style", &[json!("from")]).is_err());
        assert!(
            options::validate_options(
                "vue/no-parsing-error",
                &[json!({ "x-invalid-end-tag": false })],
            )
            .is_ok()
        );
        assert!(
            options::validate_options("vue/no-parsing-error", &[json!({ "unknown-flag": true })])
                .is_err()
        );
    }
}
