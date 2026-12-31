//! Rules of the `vue` plugin which [`oxc_vue`] runs on the whole `.vue` file.

use std::{cell::RefCell, path::Path, rc::Rc};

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

type LinterCacheKey = (Vec<&'static str>, Vec<(&'static str, String)>);

thread_local! {
    // Building a linter registers hundreds of rules, so keep one for each selection of rules and options.
    static LINTERS: RefCell<FxHashMap<LinterCacheKey, Rc<VueLinter>>> = RefCell::default();
}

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

/// Lint a `.vue` file — or a plain JS/TS module, which eslint-plugin-vue's
/// rules also cover — with the template rules among `rules`.
/// Each report comes with the names a disable comment can use for it.
pub fn lint(
    path: &Path,
    source_text: &str,
    rules: &[(RuleEnum, RuleConfig)],
    fix_kind: FixKind,
) -> Vec<(Message, Vec<String>)> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    let is_source = matches!(
        extension,
        Some("vue" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
    );
    if !is_source {
        return vec![];
    }
    // Keyed by canonical `vue/<name>` ID.
    let enabled: FxHashMap<
        &'static str,
        (&'static str, AllowWarnDeny, Option<&[serde_json::Value]>),
    > = rules
        .iter()
        .filter(|(rule, _)| rule.plugin_name() == "vue")
        .filter_map(|(rule, config)| {
            let index = TEMPLATE_RULES.binary_search_by_key(&rule.name(), |(name, _)| name).ok()?;
            let (name, vue_name) = TEMPLATE_RULES[index];
            Some((vue_name, (name, config.severity, config.options.as_deref())))
        })
        .collect();
    if enabled.is_empty() {
        return vec![];
    }

    let mut names: Vec<&'static str> = enabled.keys().copied().collect();
    names.sort_unstable();
    let mut option_key: Vec<(&'static str, String)> = enabled
        .iter()
        .filter_map(|(&vue_name, &(_, _, options))| {
            let options = options.filter(|options| !options.is_empty())?;
            let serialized = serde_json::to_string(options).ok()?;
            Some((vue_name, serialized))
        })
        .collect();
    option_key.sort_unstable_by_key(|(vue_name, _)| *vue_name);

    let cache_key = (names, option_key);
    let linter = LINTERS.with_borrow_mut(|linters| {
        if let Some(existing) = linters.get(&cache_key) {
            return Rc::clone(existing);
        }
        let rule_names: Vec<String> = cache_key.0.iter().map(ToString::to_string).collect();
        let rule_options: Vec<(String, Vec<serde_json::Value>)> = cache_key
            .1
            .iter()
            .filter_map(|&(vue_name, _)| {
                let options = enabled.get(vue_name)?.2?;
                Some((vue_name.to_string(), options.to_vec()))
            })
            .collect();
        let created = Rc::new(VueLinter::new(&rule_names, &rule_options));
        linters.insert(cache_key, Rc::clone(&created));
        created
    });

    linter
        .lint(source_text, &path.to_string_lossy())
        .into_iter()
        .filter_map(|finding| {
            let (name, severity, _) = *enabled.get(finding.rule)?;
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
        .collect()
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
