//! Rules of the `vue` plugin which [`oxc_vue`] runs on the whole `.vue` file.

use std::{path::Path, sync::Arc};

use rustc_hash::FxHashMap;

use oxc_diagnostics::OxcDiagnostic;
use oxc_span::Span;
use oxc_vue::VueLinter;

use crate::{
    AllowWarnDeny,
    config::RuleConfig,
    fixer::{CompositeFix, Fix, FixKind, Message, PossibleFixes},
    generated::vue_template_rules::TEMPLATE_RULES,
    rules::RuleEnum,
};

fn vue_rule_name(rule: &RuleEnum) -> Option<&'static str> {
    if rule.plugin_name() != "vue" {
        return None;
    }
    let index = TEMPLATE_RULES.binary_search_by_key(&rule.name(), |(name, _)| name).ok()?;
    Some(TEMPLATE_RULES[index].1)
}

/// Validate ESLint options for an `oxc_vue` rule. Returns `None` when
/// `rule` is not handled by `oxc_vue`.
pub fn validate_options(
    rule: &RuleEnum,
    options: &[serde_json::Value],
) -> Option<Result<(), String>> {
    let vue_name = vue_rule_name(rule)?;
    Some(oxc_vue::options::validate_options(vue_name, options))
}

#[derive(Default)]
pub struct VueLintOutput {
    pub reports: Vec<(Message, Vec<String>)>,
    pub html_comments: Vec<(Span, Span)>,
}

/// Precomputed `oxc_vue` linter stored on [`crate::ResolvedLinterState`], avoiding
/// per-file rule scans, JSON option serialization, and unbounded thread-local caches.
#[derive(Debug)]
pub struct ResolvedVueLinter {
    linter: VueLinter,
    /// Map from canonical `vue/<name>` ID to `(short_name, severity)`.
    enabled: FxHashMap<&'static str, (&'static str, AllowWarnDeny)>,
}

impl ResolvedVueLinter {
    /// Build a precomputed Vue linter from active rules, or `None` when no `oxc_vue` rules are enabled.
    pub fn from_rules(rules: &[(RuleEnum, RuleConfig)]) -> Option<Arc<Self>> {
        let mut enabled: FxHashMap<&'static str, (&'static str, AllowWarnDeny)> =
            FxHashMap::default();
        let mut rule_names: Vec<String> = Vec::new();
        let mut rule_options: Vec<(String, Vec<serde_json::Value>)> = Vec::new();

        for (rule, config) in rules {
            if rule.plugin_name() != "vue" {
                continue;
            }
            let Ok(index) = TEMPLATE_RULES.binary_search_by_key(&rule.name(), |(name, _)| name)
            else {
                continue;
            };
            let (name, vue_name) = TEMPLATE_RULES[index];
            enabled.insert(vue_name, (name, config.severity));
            rule_names.push(vue_name.to_string());
            if let Some(options) = config.options.as_deref().filter(|opts| !opts.is_empty()) {
                rule_options.push((vue_name.to_string(), options.to_vec()));
            }
        }

        if enabled.is_empty() {
            return None;
        }

        let linter = VueLinter::new(&rule_names, &rule_options);
        Some(Arc::new(Self { linter, enabled }))
    }

    /// Lint a `.vue` file — or a plain JS/TS module when module-level Vue rules are enabled —
    /// returning raw reports (to be filtered by Oxlint's `DisableDirectives`) and AST-verified
    /// HTML comment `(comment_span, body_span)` pairs.
    pub fn lint(&self, path: &Path, source_text: &str, fix_kind: FixKind) -> VueLintOutput {
        let extension = path.extension().and_then(|extension| extension.to_str());
        let is_vue = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("vue"));
        if !is_vue {
            let is_module = matches!(
                extension,
                Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
            );
            if !is_module || !self.linter.has_module_rules() {
                return VueLintOutput::default();
            }
        }

        let result = self.linter.lint_raw(source_text, &path.to_string_lossy());
        let reports = result
            .findings
            .into_iter()
            .filter_map(|finding| {
                let (name, severity) = *self.enabled.get(finding.rule)?;
                let diagnostic = OxcDiagnostic::warn(finding.message)
                    .with_label(Span::new(finding.start, finding.end))
                    .with_error_code("eslint-plugin-vue", name.to_string())
                    .with_severity(severity.into());
                let fixes = if !finding.edits.is_empty() && fix_kind.can_apply(FixKind::SafeFix) {
                    let edits = finding
                        .edits
                        .into_iter()
                        .map(|edit| Fix::new(edit.text, Span::new(edit.start, edit.end)))
                        .collect();
                    PossibleFixes::Single(
                        CompositeFix::merge_fixes(edits, source_text).with_kind(FixKind::SafeFix),
                    )
                } else {
                    PossibleFixes::None
                };
                Some((Message::new(diagnostic, fixes), vec![format!("vue/{name}")]))
            })
            .collect();

        let html_comments = result
            .html_comments
            .into_iter()
            .map(|c| {
                (Span::new(c.comment_start, c.comment_end), Span::new(c.body_start, c.body_end))
            })
            .collect();

        VueLintOutput { reports, html_comments }
    }
}

#[test]
fn every_template_rule_is_declared() {
    assert!(TEMPLATE_RULES.is_sorted_by_key(|(name, _)| name));
    let missing: Vec<&str> = TEMPLATE_RULES
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| {
            !crate::rules::RULES
                .iter()
                .any(|rule| rule.plugin_name() == "vue" && rule.name() == *name)
        })
        .collect();
    assert!(missing.is_empty(), "{missing:?}");

    let unimplemented: Vec<(&str, &str)> = TEMPLATE_RULES
        .iter()
        .copied()
        .filter(|&(name, vue_name)| {
            vue_name != format!("vue/{name}") || !oxc_vue::rules::is_native_rule(vue_name)
        })
        .collect();
    assert!(
        unimplemented.is_empty(),
        "non-canonical or unimplemented oxc_vue rules: {unimplemented:?}"
    );

    // Ensure every declared rule has an explicit arm in `NativeRuleSet::build`.
    let all_vue_names: Vec<String> =
        TEMPLATE_RULES.iter().map(|(_, vue_name)| (*vue_name).to_string()).collect();
    let _ = VueLinter::new(&all_vue_names, &[]);

    let config_mismatches: Vec<(&str, bool, bool)> = TEMPLATE_RULES
        .iter()
        .copied()
        .filter_map(|(name, vue_name)| {
            let rule = crate::rules::RULES
                .iter()
                .find(|r| r.plugin_name() == "vue" && r.name() == name)?;
            let expected = oxc_vue::options::supports_options(vue_name);
            (rule.has_config() != expected).then_some((name, rule.has_config(), expected))
        })
        .collect();
    assert!(
        config_mismatches.is_empty(),
        "oxc_linter RuleFlags::HAS_CONFIG out of sync with oxc_vue::options::supports_options: {config_mismatches:?}"
    );
}
