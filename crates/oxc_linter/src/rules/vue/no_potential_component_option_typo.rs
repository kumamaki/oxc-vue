use oxc_ast::{AstKind, ast::ObjectPropertyKind};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};
use rustc_hash::FxHashSet;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    rule::{DefaultRuleConfig, Rule},
    utils::is_vue_component_options_object,
};

const VUE_OPTIONS: &[&str] = &[
    "data",
    "props",
    "propsData",
    "computed",
    "methods",
    "watch",
    "el",
    "template",
    "render",
    "renderError",
    "staticRenderFns",
    "beforeCreate",
    "created",
    "beforeDestroy",
    "destroyed",
    "beforeMount",
    "mounted",
    "beforeUpdate",
    "updated",
    "activated",
    "deactivated",
    "errorCaptured",
    "serverPrefetch",
    "directives",
    "components",
    "transitions",
    "filters",
    "provide",
    "inject",
    "model",
    "parent",
    "mixins",
    "name",
    "extends",
    "delimiters",
    "comments",
    "inheritAttrs",
    "setup",
    "emits",
    "beforeUnmount",
    "unmounted",
    "renderTracked",
    "renderTriggered",
];

const VUE_ROUTER_OPTIONS: &[&str] = &["beforeRouteEnter", "beforeRouteUpdate", "beforeRouteLeave"];

const NUXT_OPTIONS: &[&str] = &[
    "asyncData",
    "fetch",
    "head",
    "key",
    "layout",
    "loading",
    "middleware",
    "scrollToTop",
    "transition",
    "validate",
    "watchQuery",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
enum Preset {
    #[serde(rename = "all")]
    All,
    #[serde(rename = "vue")]
    Vue,
    #[serde(rename = "vue-router")]
    VueRouter,
    #[serde(rename = "nuxt")]
    Nuxt,
}

fn default_presets() -> Vec<Preset> {
    vec![Preset::Vue]
}

fn default_threshold() -> usize {
    1
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoPotentialComponentOptionTypoConfig {
    #[serde(default = "default_presets")]
    presets: Vec<Preset>,
    custom: Vec<String>,
    #[serde(default = "default_threshold")]
    threshold: usize,
}

impl Default for NoPotentialComponentOptionTypoConfig {
    fn default() -> Self {
        Self { presets: default_presets(), custom: Vec::new(), threshold: default_threshold() }
    }
}

#[derive(Debug, Clone)]
struct NoPotentialComponentOptionTypoState {
    candidates: Vec<String>,
    candidate_set: FxHashSet<String>,
    threshold: usize,
}

#[derive(Debug, Clone)]
pub struct NoPotentialComponentOptionTypo(Box<NoPotentialComponentOptionTypoState>);

impl Default for NoPotentialComponentOptionTypo {
    fn default() -> Self {
        Self::from_config(NoPotentialComponentOptionTypoConfig::default())
    }
}

impl NoPotentialComponentOptionTypo {
    fn from_config(config: NoPotentialComponentOptionTypoConfig) -> Self {
        let mut candidates = Vec::new();
        let mut candidate_set = FxHashSet::default();
        let mut add = |opt: &str| {
            if candidate_set.insert(opt.to_string()) {
                candidates.push(opt.to_string());
            }
        };
        for item in &config.custom {
            add(item);
        }
        for preset in config.presets {
            match preset {
                Preset::All => {
                    for opt in NUXT_OPTIONS
                        .iter()
                        .chain(VUE_ROUTER_OPTIONS.iter())
                        .chain(VUE_OPTIONS.iter())
                    {
                        add(opt);
                    }
                }
                Preset::Vue => {
                    for opt in VUE_OPTIONS {
                        add(opt);
                    }
                }
                Preset::VueRouter => {
                    for opt in VUE_ROUTER_OPTIONS {
                        add(opt);
                    }
                }
                Preset::Nuxt => {
                    for opt in NUXT_OPTIONS {
                        add(opt);
                    }
                }
            }
        }
        Self(Box::new(NoPotentialComponentOptionTypoState {
            candidates,
            candidate_set,
            threshold: config.threshold.max(1),
        }))
    }
}

fn potential_typo_diagnostic(name: &str, suggestions: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!(
        "'{name}' may be a typo, which is similar to option [{suggestions}]."
    ))
    .with_label(span)
}

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow potential typos in Vue component option names.
    ///
    /// ### Why is this bad?
    ///
    /// Misspelled component options like `method` or `createds` are silently ignored by Vue at runtime.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   method: {},
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   methods: {},
    /// })
    /// ```
    NoPotentialComponentOptionTypo,
    vue,
    restriction,
    suggestion,
    config = NoPotentialComponentOptionTypoConfig,
    version = "next",
    short_description = "Disallow a potential typo in your component property.",
);

impl Rule for NoPotentialComponentOptionTypo {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let config = DefaultRuleConfig::<NoPotentialComponentOptionTypoConfig>::from_value(value)
            .map(DefaultRuleConfig::into_inner)?;
        Ok(Self::from_config(config))
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        if self.0.candidates.is_empty() {
            return;
        }
        let AstKind::ObjectExpression(obj) = node.kind() else {
            return;
        };
        if !is_vue_component_options_object(node, ctx) {
            return;
        }

        for prop_kind in &obj.properties {
            let key = match prop_kind {
                ObjectPropertyKind::ObjectProperty(prop) => &prop.key,
                ObjectPropertyKind::MethodProperty(method) => &method.key,
                ObjectPropertyKind::SpreadProperty(_) => continue,
            };
            let Some(name) = key.static_name().and_then(|n| n.as_str().map(str::to_owned)) else {
                continue;
            };
            if self.0.candidate_set.contains(&name) {
                continue;
            }
            let mut matches: Vec<(&str, usize)> = self
                .0
                .candidates
                .iter()
                .filter_map(|candidate| {
                    let dist = edit_distance(candidate, &name);
                    (dist > 0 && dist <= self.0.threshold).then_some((candidate.as_str(), dist))
                })
                .collect();
            if matches.is_empty() {
                continue;
            }
            matches.sort_by_key(|&(_, dist)| dist);
            let joined: String = matches.iter().map(|&(opt, _)| opt).collect::<Vec<_>>().join(",");
            let key_span = key.span();
            let first_suggestion = matches[0].0.to_string();
            ctx.diagnostic_with_suggestion(
                potential_typo_diagnostic(&name, &joined, key_span),
                |fixer| fixer.replace(key_span, first_suggestion),
            );
        }
    }
}

/// Levenshtein edit distance (character-based, matching `eslint-plugin-vue`'s `editDistance`).
fn edit_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        ("export default defineComponent({ methods: {}, created() {} })", None),
        (
            "export default defineComponent({ beforeRouteEnter() {} })",
            Some(serde_json::json!([{ "presets": ["vue-router"] }])),
        ),
    ];
    let fail = vec![("export default defineComponent({ method: {} })", None)];
    let fix = vec![(
        "export default defineComponent({ method: {} })",
        "export default defineComponent({ methods: {} })",
        None,
    )];

    Tester::new(
        NoPotentialComponentOptionTypo::NAME,
        NoPotentialComponentOptionTypo::PLUGIN,
        pass,
        fail,
    )
    .expect_fix(fix)
    .test();
}
