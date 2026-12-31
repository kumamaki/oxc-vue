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

/// Byte spans of an HTML `<!-- ... -->` comment outside `<script>`/`<style>` blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtmlCommentSpan {
    pub comment_start: u32,
    pub comment_end: u32,
    pub body_start: u32,
    pub body_end: u32,
}

/// Unfiltered findings plus AST-verified HTML comments returned by [`VueLinter::lint_raw`].
#[derive(Debug, Default)]
pub struct LintResult {
    pub findings: Vec<Finding>,
    pub html_comments: Vec<HtmlCommentSpan>,
}

#[derive(Debug)]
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

    /// Whether any enabled rule applies to standalone `.js`/`.ts`/`.jsx`/`.tsx` modules.
    pub const fn has_module_rules(&self) -> bool {
        self.rules.has_module_rules()
    }

    /// Lint a file without applying template disable comments, returning raw findings
    /// and AST-verified HTML comments for downstream directive engines (such as Oxlint's
    /// `DisableDirectives`).
    pub fn lint_raw(&self, source: &str, filename: &str) -> LintResult {
        if self.rules.is_empty() {
            return LintResult::default();
        }
        let is_vue = std::path::Path::new(filename)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vue"));
        let mut findings = Vec::new();
        let html_comments = if is_vue {
            rules::run_native_sfc_rules(source, filename, &self.rules, &mut findings)
        } else {
            rules::run_native_module_rules(source, filename, &self.rules, &mut findings);
            Vec::new()
        };
        LintResult { findings, html_comments }
    }

    /// Lint a file and filter findings against AST-verified HTML disable comments.
    pub fn lint(&self, source: &str, filename: &str) -> Vec<Finding> {
        let mut result = self.lint_raw(source, filename);
        if !result.findings.is_empty()
            && let Some(suppressions) =
                suppressions::SuppressionMap::from_comments(source, &result.html_comments)
        {
            suppressions.retain(&mut result.findings);
        }
        result.findings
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
                "vue/no-deprecated-v-bind-sync".to_string(),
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
        assert_eq!(findings[0].rule, "vue/no-deprecated-v-bind-sync");
        assert_eq!(findings[1].rule, "vue/v-for-delimiter-style");
        assert_eq!(findings[1].edits.len(), 1);
        assert_eq!(findings[1].edits[0].text, "of");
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

        let sync_linter = VueLinter::new(&["vue/no-deprecated-v-bind-sync".to_string()], &[]);
        let findings = sync_linter.lint(
            r#"<template><tr v-on:is="myRow" :some-prop.sync="val"></template>"#,
            "UnclosedTr.vue",
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "vue/no-deprecated-v-bind-sync");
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

    #[test]
    fn v_pre_closes_properly_for_subsequent_parse_error_checks() {
        let linter = VueLinter::new(&["vue/no-parsing-error".to_string()], &[]);
        let sfc = "<template><div v-pre>{{ + }}</div><div>{{ + }}</div></template>";
        let findings = linter.lint(sfc, "App.vue");
        assert_eq!(findings.len(), 1, "expected parse error after v-pre closes: {findings:?}");
        assert!(findings[0].start as usize > sfc.find("</div>").unwrap());
    }

    #[test]
    fn handles_non_ascii_dynamic_args_selectors_comments_and_cyclic_types() {
        // 1. Non-ASCII trailing text after dynamic directive argument in `no-dollar-el`.
        let dollar_el = VueLinter::new(&["vue/no-dollar-el".to_string()], &[]);
        let _ = dollar_el.lint("<template><Comp #[$el].日本語 /></template>", "App.vue");

        // 2. Non-ASCII unrecognized characters in `block-order` selector config.
        let block_order = VueLinter::new(
            &["vue/block-order".to_string()],
            &[(
                "vue/block-order".to_string(),
                vec![json!({ "order": ["script:日本語", "template"] })],
            )],
        );
        let _ = block_order.lint("<template><div /></template><script setup></script>", "App.vue");

        // 3. Cyclic TypeScript type aliases in `defineEmits` / `defineSlots`.
        let cyclic = VueLinter::new(
            &["vue/require-explicit-emits".to_string(), "vue/require-explicit-slots".to_string()],
            &[],
        );
        let sfc = r#"<script setup lang="ts">
type A = B
type B = A
const emit = defineEmits<A>()
defineSlots<A>()
emit('foo')
</script>
<template><slot /></template>"#;
        let _ = cyclic.lint(sfc, "App.vue");

        // 4. Non-ASCII comment before reorderable component property emits char-boundary edits or none.
        let order = VueLinter::new(&["vue/order-in-components".to_string()], &[]);
        let sfc = "<script>\nexport default {\n  methods: {} /* comment */, // 日本語\n  name: 'Foo'\n}\n</script>";
        for finding in order.lint(sfc, "App.vue") {
            for edit in &finding.edits {
                assert!(sfc.is_char_boundary(edit.start as usize));
                assert!(sfc.is_char_boundary(edit.end as usize));
            }
        }

        // 5. `no-unsupported-features` rejects invalid semver and supports spaced comparators.
        assert!(
            options::validate_options(
                "vue/no-unsupported-features",
                &[json!({ "version": "not-a-semver" })],
            )
            .is_err()
        );
        let spaced = VueLinter::new(
            &["vue/no-unsupported-features".to_string()],
            &[("vue/no-unsupported-features".to_string(), vec![json!({ "version": ">= 3.1.0" })])],
        );
        let findings = spaced.lint("<template><div v-memo=\"[a]\" /></template>", "App.vue");
        assert_eq!(findings.len(), 1);

        // 6. `<!-- eslint-disable -->` inside a `<script>` string literal must not suppress template findings.
        let v_html = VueLinter::new(&["vue/no-v-html".to_string()], &[]);
        let sfc = "<script setup>\nconst s = '<!-- eslint-disable -->'\n</script>\n<template><div v-html=\"s\" /></template>";
        assert_eq!(v_html.lint(sfc, "App.vue").len(), 1);
    }

    #[test]
    fn valueless_attributes_and_html_table_scope_do_not_false_positive() {
        // Valueless attributes separated by whitespace must not trigger `missing-whitespace-between-attributes`,
        // while truly adjacent quoted attributes still do.
        let parse_err = VueLinter::new(&["vue/no-parsing-error".to_string()], &[]);
        let ok = "<template><section id=\"ci\" data-reveal aria-labelledby=\"h\"><button v-else @pointerdown.stop @click=\"fn\">ok</button></section></template>";
        assert_eq!(parse_err.lint(ok, "App.vue").len(), 0);
        let bad = "<template><div a=\"1\"b=\"2\" /></template>";
        let bad_findings = parse_err.lint(bad, "App.vue");
        assert_eq!(bad_findings.len(), 1);
        assert!(bad_findings[0].message.contains("missing-whitespace-between-attributes"));

        // `<th scope="col">` is an HTML attribute, not a Vue slot-scope variable; `<template scope="row">` still is.
        let scope_rules = VueLinter::new(
            &[
                "vue/no-unused-vars".to_string(),
                "vue/no-template-shadow".to_string(),
                "vue/attributes-order".to_string(),
            ],
            &[],
        );
        let html_table = "<script setup>\nconst col = 1\n</script>\n<template><table><thead><tr><th class=\"col\" scope=\"col\">H</th></tr></thead></table></template>";
        assert_eq!(scope_rules.lint(html_table, "App.vue").len(), 0);

        let legacy_slot = "<template><Comp><template scope=\"row\"><span>ok</span></template></Comp></template>";
        let slot_findings = scope_rules.lint(legacy_slot, "App.vue");
        assert_eq!(slot_findings.len(), 1);
        assert_eq!(slot_findings[0].rule, "vue/no-unused-vars");
    }
}
