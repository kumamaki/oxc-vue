//! Lints Vue single-file components with [Vize](https://github.com/ubugeeei-prod/vize).

pub mod options;

use serde_json::Value;
use vize_linter::Linter;

/// A report on a `.vue` file, with byte offsets into the whole file.
#[derive(Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub message: String,
    pub start: u32,
    pub end: u32,
    /// Replacements which together fix the report. Empty if Vize has no fix for it.
    pub edits: Vec<Edit>,
}

#[derive(Debug)]
pub struct Edit {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

pub struct VueLinter {
    linter: Linter,
    rules: Vec<String>,
}

impl VueLinter {
    /// `rules` are full names, such as `vue/require-v-for-key`.
    /// `rule_options` are `(vize_rule_name, eslint_options_array)` pairs for
    /// rules configured with non-default options.
    pub fn new(rules: Vec<String>, rule_options: &[(String, Vec<Value>)]) -> Self {
        let mut linter = Linter::new()
            .with_enabled_rules(Some(rules.iter().map(|rule| rule.as_str().into()).collect()));
        if !rule_options.is_empty() {
            let config_options = options::build_config_options(rule_options)
                .expect("Vue rule options should be validated at config load");
            if !config_options.is_empty() {
                linter = linter.with_config_rule_options(&config_options);
            }
        }
        Self { linter, rules }
    }

    pub fn lint(&self, source: &str, filename: &str) -> Vec<Finding> {
        // eslint-plugin-vue's rules also run on plain JavaScript and
        // TypeScript modules, where they see the module as one script block.
        let is_vue = filename.ends_with(".vue");
        let result = if is_vue {
            self.linter.lint_sfc(source, filename)
        } else {
            self.linter.lint_module(source, filename)
        };
        result
            .diagnostics
            .into_iter()
            // Vize adds parser reports of its own to any selection of rules.
            .filter(|diagnostic| self.rules.iter().any(|rule| rule == diagnostic.rule_name))
            .map(|diagnostic| Finding {
                rule: diagnostic.rule_name,
                message: diagnostic.message.to_string(),
                start: diagnostic.start,
                end: diagnostic.end,
                edits: diagnostic.fix.map_or_else(Vec::new, |fix| {
                    fix.edits
                        .into_iter()
                        .map(|edit| Edit {
                            start: edit.start,
                            end: edit.end,
                            text: edit.new_text.to_string(),
                        })
                        .collect()
                }),
            })
            .collect()
    }
}
