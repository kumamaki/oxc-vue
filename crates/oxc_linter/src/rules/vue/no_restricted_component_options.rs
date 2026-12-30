use lazy_regex::regex::{Regex, RegexBuilder};
use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectExpression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::GetSpan;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::{DefaultRuleConfig, Rule},
    utils::is_vue_component_options_object,
};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
enum RawRestrictedOption {
    Name(StringOrVec),
    Object { name: StringOrVec, message: Option<String> },
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
struct NoRestrictedComponentOptionsConfig(Vec<RawRestrictedOption>);

#[derive(Debug, Clone)]
enum StepMatcher {
    Wildcard,
    Exact(String),
    Regex(Regex),
}

impl StepMatcher {
    fn matches(&self, value: &str) -> bool {
        match self {
            Self::Wildcard => true,
            Self::Exact(s) => s == value,
            Self::Regex(re) => re.is_match(value),
        }
    }
}

#[derive(Debug, Clone)]
struct RestrictedOptionEntry {
    steps: Vec<StepMatcher>,
    message: Option<String>,
}

#[derive(Debug, Default, Clone)]
#[expect(clippy::box_collection)] // Thin pointer keeps `RuleEnum` <= 16 bytes.
pub struct NoRestrictedComponentOptions(Box<Vec<RestrictedOptionEntry>>);

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow specific component options (or nested option paths) in Vue components.
    ///
    /// ### Why is this bad?
    ///
    /// Enforces migration away from deprecated or banned component options (such as `model` or `init`).
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule with `["init"]`:
    /// ```js
    /// export default defineComponent({
    ///   init() {},
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule with `["init"]`:
    /// ```js
    /// export default defineComponent({
    ///   created() {},
    /// })
    /// ```
    NoRestrictedComponentOptions,
    vue,
    restriction,
    config = NoRestrictedComponentOptionsConfig,
    version = "next",
    short_description = "Disallow specific component option.",
);

impl Rule for NoRestrictedComponentOptions {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let raw_items: Vec<RawRestrictedOption> = match value {
            serde_json::Value::Array(items) => {
                serde_json::from_value(serde_json::Value::Array(items))?
            }
            other => {
                DefaultRuleConfig::<NoRestrictedComponentOptionsConfig>::from_value(other)?
                    .into_inner()
                    .0
            }
        };
        let mut entries = Vec::with_capacity(raw_items.len());
        for item in raw_items {
            let (names, message) = match item {
                RawRestrictedOption::Name(names) => (names, None),
                RawRestrictedOption::Object { name, message } => (name, message),
            };
            let raw_steps = match names {
                StringOrVec::One(s) => vec![s],
                StringOrVec::Many(v) => v,
            };
            if raw_steps.is_empty() {
                continue;
            }
            let mut steps = Vec::with_capacity(raw_steps.len());
            for step in raw_steps {
                steps.push(compile_step(&step).map_err(serde::de::Error::custom)?);
            }
            entries.push(RestrictedOptionEntry { steps, message });
        }
        Ok(Self(Box::new(entries)))
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        if self.0.is_empty() {
            return;
        }
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if is_vue_component_options_object(node, ctx) {
                    for entry in self.0.iter() {
                        verify_path(
                            obj,
                            &entry.steps,
                            entry.message.as_deref(),
                            &mut Vec::new(),
                            ctx,
                        );
                    }
                }
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && call
                        .callee
                        .get_identifier_reference()
                        .is_some_and(|id| id.name == "defineOptions") =>
            {
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression())
                    && let Expression::ObjectExpression(obj) = arg.get_inner_expression()
                {
                    for entry in self.0.iter() {
                        verify_path(
                            obj,
                            &entry.steps,
                            entry.message.as_deref(),
                            &mut Vec::new(),
                            ctx,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn verify_path(
    obj: &ObjectExpression<'_>,
    steps: &[StepMatcher],
    custom_message: Option<&str>,
    path: &mut Vec<String>,
    ctx: &LintContext<'_>,
) {
    let Some((first, rest)) = steps.split_first() else {
        return;
    };
    for prop_kind in &obj.properties {
        let (key_name, report_span, next_obj) = match (first, prop_kind) {
            (StepMatcher::Wildcard, ObjectPropertyKind::SpreadProperty(spread)) => {
                ("*".to_string(), spread.span, None)
            }
            (StepMatcher::Wildcard, ObjectPropertyKind::ObjectProperty(prop)) => (
                "*".to_string(),
                prop.key.span(),
                match prop.value.get_inner_expression() {
                    Expression::ObjectExpression(inner) => Some(inner),
                    _ => None,
                },
            ),
            (StepMatcher::Wildcard, ObjectPropertyKind::MethodProperty(method)) => {
                ("*".to_string(), method.key.span(), None)
            }
            (matcher, ObjectPropertyKind::ObjectProperty(prop)) => {
                let Some(name) = prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                else {
                    continue;
                };
                if !matcher.matches(&name) {
                    continue;
                }
                let next_obj = match prop.value.get_inner_expression() {
                    Expression::ObjectExpression(inner) => Some(inner),
                    _ => None,
                };
                (name, prop.key.span(), next_obj)
            }
            (matcher, ObjectPropertyKind::MethodProperty(method)) => {
                let Some(name) =
                    method.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                else {
                    continue;
                };
                if !matcher.matches(&name) {
                    continue;
                }
                (name, method.key.span(), None)
            }
            (_, ObjectPropertyKind::SpreadProperty(_)) => continue,
        };

        path.push(key_name);
        if rest.is_empty() {
            let message = custom_message.map_or_else(
                || format!("Using `{}` is not allowed.", path.join(".")),
                str::to_owned,
            );
            ctx.diagnostic(OxcDiagnostic::warn(message).with_label(report_span));
        } else if let Some(inner) = next_obj {
            verify_path(inner, rest, custom_message, path, ctx);
        }
        path.pop();
    }
}

fn compile_step(raw: &str) -> Result<StepMatcher, String> {
    if raw == "*" {
        return Ok(StepMatcher::Wildcard);
    }
    if let Some(rest) = raw.strip_prefix('/')
        && let Some(last_slash) = rest.rfind('/')
        && last_slash > 0
    {
        let body = &rest[..last_slash];
        let flags = &rest[last_slash + 1..];
        let mut builder = RegexBuilder::new(body);
        for flag in flags.chars() {
            match flag {
                'i' => {
                    builder.case_insensitive(true);
                }
                'm' => {
                    builder.multi_line(true);
                }
                's' => {
                    builder.dot_matches_new_line(true);
                }
                'g' | 'u' | 'v' | 'y' => {}
                other => return Err(format!("Unsupported regex flag '{other}'")),
            }
        }
        return builder.build().map(StepMatcher::Regex).map_err(|e| e.to_string());
    }
    Ok(StepMatcher::Exact(raw.to_string()))
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![(
        "export default defineComponent({ created() {} })",
        Some(serde_json::json!(["init"])),
    )];
    let fail = vec![
        ("export default defineComponent({ init() {} })", Some(serde_json::json!(["init"]))),
        (
            "export default defineComponent({ props: { foo: { type: String, required: true } } })",
            Some(serde_json::json!([["props", "*", "required"]])),
        ),
    ];

    Tester::new(
        NoRestrictedComponentOptions::NAME,
        NoRestrictedComponentOptions::PLUGIN,
        pass,
        fail,
    )
    .test();
}
