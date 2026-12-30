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

thread_local! {
    // Building a linter registers hundreds of rules, so keep one for each selection of rules.
    static LINTERS: RefCell<FxHashMap<Vec<&'static str>, Rc<VueLinter>>> = RefCell::default();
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
    // Keyed by the name in Vize.
    let enabled: FxHashMap<&'static str, (&'static str, AllowWarnDeny)> = rules
        .iter()
        .filter(|(rule, _)| rule.plugin_name() == "vue")
        .filter_map(|(rule, config)| {
            let index = TEMPLATE_RULES.binary_search_by_key(&rule.name(), |(name, _)| name).ok()?;
            let (name, vize_name) = TEMPLATE_RULES[index];
            Some((vize_name, (name, config.severity)))
        })
        .collect();
    if enabled.is_empty() {
        return vec![];
    }

    let mut names: Vec<&'static str> = enabled.keys().copied().collect();
    names.sort_unstable();
    let linter = LINTERS.with_borrow_mut(|linters| {
        Rc::clone(linters.entry(names).or_insert_with_key(|names| {
            Rc::new(VueLinter::new(names.iter().map(ToString::to_string).collect()))
        }))
    });

    linter
        .lint(source_text, &path.to_string_lossy())
        .into_iter()
        .filter_map(|finding| {
            let (name, severity) = *enabled.get(finding.rule)?;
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
}
