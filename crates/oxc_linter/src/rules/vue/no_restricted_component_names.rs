use lazy_regex::regex::{Regex, RegexBuilder};
use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectExpression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::{DefaultRuleConfig, Rule},
    utils::{
        is_vue_component_options_object,
        vue_casing::{kebab_case, pascal_case},
    },
};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
enum RawRestrictedComponentName {
    Name(String),
    Object { name: String, message: Option<String>, suggest: Option<String> },
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
struct NoRestrictedComponentNamesConfig(Vec<RawRestrictedComponentName>);

#[derive(Debug, Clone)]
enum ComponentNameMatcher {
    Regex(Regex),
    CasePair { pascal: String, kebab: String },
}

impl ComponentNameMatcher {
    fn matches(&self, value: &str) -> bool {
        match self {
            Self::Regex(re) => re.is_match(value),
            Self::CasePair { pascal, kebab } => value == pascal || value == kebab,
        }
    }
}

#[derive(Debug, Clone)]
struct RestrictedEntry {
    matcher: ComponentNameMatcher,
    message: Option<String>,
    suggest: Option<String>,
}

#[derive(Debug, Default, Clone)]
#[expect(clippy::box_collection)] // Thin pointer keeps `RuleEnum` <= 16 bytes.
pub struct NoRestrictedComponentNames(Box<Vec<RestrictedEntry>>);

fn disallowed_component_name_diagnostic(message: String, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(message).with_label(span)
}

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow specific component `name` declarations in Options API or `defineOptions()`.
    ///
    /// ### Why is this bad?
    ///
    /// Prevents deprecated or forbidden component names from being introduced.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule with `["BadName"]`:
    /// ```js
    /// export default defineComponent({
    ///   name: 'BadName',
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule with `["BadName"]`:
    /// ```js
    /// export default defineComponent({
    ///   name: 'GoodName',
    /// })
    /// ```
    NoRestrictedComponentNames,
    vue,
    restriction,
    suggestion,
    config = NoRestrictedComponentNamesConfig,
    version = "next",
    short_description = "Disallow specific component names.",
);

impl Rule for NoRestrictedComponentNames {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let raw_items: Vec<RawRestrictedComponentName> = match value {
            serde_json::Value::Array(items) => {
                serde_json::from_value(serde_json::Value::Array(items))?
            }
            other => {
                DefaultRuleConfig::<NoRestrictedComponentNamesConfig>::from_value(other)?
                    .into_inner()
                    .0
            }
        };
        let mut entries = Vec::with_capacity(raw_items.len());
        for item in raw_items {
            let (name, message, suggest) = match item {
                RawRestrictedComponentName::Name(name) => (name, None, None),
                RawRestrictedComponentName::Object { name, message, suggest } => {
                    (name, message, suggest)
                }
            };
            let matcher =
                compile_component_name_matcher(&name).map_err(serde::de::Error::custom)?;
            entries.push(RestrictedEntry { matcher, message, suggest });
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
                    self.verify_object(obj, ctx);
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
                    self.verify_object(obj, ctx);
                }
            }
            _ => {}
        }
    }
}

impl NoRestrictedComponentNames {
    fn verify_object(&self, obj: &ObjectExpression<'_>, ctx: &LintContext<'_>) {
        let Some(name_value) = obj.properties.iter().find_map(|prop_kind| {
            let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                return None;
            };
            prop.key.is_specific_static_name("name").then_some(&prop.value)
        }) else {
            return;
        };

        let Some(component_name) = extract_string_value(name_value) else {
            return;
        };
        if component_name.is_empty() {
            return;
        }

        for entry in self.0.iter() {
            if !entry.matcher.matches(&component_name) {
                continue;
            }
            let message = entry.message.clone().unwrap_or_else(|| {
                format!("Using component name `{component_name}` is not allowed.")
            });
            let diagnostic = disallowed_component_name_diagnostic(message, name_value.span());
            if let Some(suggest) = &entry.suggest {
                let replacement = serde_json::to_string(suggest).unwrap_or_default();
                ctx.diagnostic_with_suggestion(diagnostic, |fixer| {
                    fixer.replace(name_value.span(), replacement)
                });
            } else {
                ctx.diagnostic(diagnostic);
            }
        }
    }
}

fn compile_component_name_matcher(raw: &str) -> Result<ComponentNameMatcher, String> {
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
        return builder.build().map(ComponentNameMatcher::Regex).map_err(|e| e.to_string());
    }
    Ok(ComponentNameMatcher::CasePair { pascal: pascal_case(raw), kebab: kebab_case(raw) })
}

fn extract_string_value(expr: &Expression<'_>) -> Option<String> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(lit) => lit.value.as_str().map(str::to_owned),
        Expression::NumericLiteral(lit) => Some(lit.value.to_string()),
        Expression::BooleanLiteral(lit) => Some(lit.value.to_string()),
        Expression::BigIntLiteral(lit) => Some(lit.value.to_string()),
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
            tpl.single_quasi().and_then(|q| q.as_str().map(str::to_owned))
        }
        _ => None,
    }
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![(
        "export default defineComponent({ name: 'GoodComp' })",
        Some(serde_json::json!(["BadComp"])),
    )];
    let fail = vec![
        (
            "export default defineComponent({ name: 'bad-comp' })",
            Some(serde_json::json!(["BadComp"])),
        ),
        (
            "export default defineComponent({ name: 'BadComp' })",
            Some(serde_json::json!([{ "name": "BadComp", "suggest": "GoodComp" }])),
        ),
    ];
    let fix = vec![(
        "export default defineComponent({ name: 'BadComp' })",
        "export default defineComponent({ name: \"GoodComp\" })",
        Some(serde_json::json!([{ "name": "BadComp", "suggest": "GoodComp" }])),
    )];

    Tester::new(NoRestrictedComponentNames::NAME, NoRestrictedComponentNames::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
