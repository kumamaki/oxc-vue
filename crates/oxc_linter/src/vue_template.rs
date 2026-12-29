//! Rules of the `vue` plugin which [`oxc_vue`] runs on the whole `.vue` file.

use std::{cell::RefCell, path::Path, rc::Rc};

use rustc_hash::FxHashMap;

use oxc_diagnostics::OxcDiagnostic;
use oxc_span::Span;
use oxc_vue::VueLinter;

use crate::{
    AllowWarnDeny,
    config::RuleConfig,
    fixer::{Message, PossibleFixes},
    rules::RuleEnum,
};

/// Names of the rules of the `vue` plugin which run here.
const TEMPLATE_RULES: &[&str] = &["require-v-for-key"];

thread_local! {
    // Building a linter registers hundreds of rules, so keep one for each selection of rules.
    static LINTERS: RefCell<FxHashMap<Vec<&'static str>, Rc<VueLinter>>> = RefCell::default();
}

/// Lint a `.vue` file with the template rules among `rules`.
/// Each report comes with the names a disable comment can use for it.
pub fn lint(
    path: &Path,
    source_text: &str,
    rules: &[(RuleEnum, RuleConfig)],
) -> Vec<(Message, Vec<String>)> {
    if path.extension().is_none_or(|extension| extension != "vue") {
        return vec![];
    }
    let enabled: FxHashMap<&'static str, AllowWarnDeny> = rules
        .iter()
        .filter(|(rule, _)| rule.plugin_name() == "vue" && TEMPLATE_RULES.contains(&rule.name()))
        .map(|(rule, config)| (rule.name(), config.severity))
        .collect();
    if enabled.is_empty() {
        return vec![];
    }

    let mut names: Vec<&'static str> = enabled.keys().copied().collect();
    names.sort_unstable();
    let linter = LINTERS.with_borrow_mut(|linters| {
        Rc::clone(linters.entry(names).or_insert_with_key(|names| {
            Rc::new(VueLinter::new(names.iter().map(|name| format!("vue/{name}")).collect()))
        }))
    });

    linter
        .lint(source_text, &path.to_string_lossy())
        .into_iter()
        .filter_map(|finding| {
            let name = finding.rule.strip_prefix("vue/")?;
            let severity = *enabled.get(name)?;
            let diagnostic = OxcDiagnostic::warn(finding.message)
                .with_label(Span::new(finding.start, finding.end))
                .with_error_code("eslint-plugin-vue", name.to_string())
                .with_severity(severity.into());
            Some((Message::new(diagnostic, PossibleFixes::None), vec![finding.rule.to_string()]))
        })
        .collect()
}
