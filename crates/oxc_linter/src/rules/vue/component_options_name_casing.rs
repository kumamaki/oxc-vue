use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectProperty, ObjectPropertyKind, PropertyKey},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};
use oxc_str::JSStr;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    fixer::{RuleFix, RuleFixer},
    rule::{DefaultRuleConfig, Rule},
    utils::{
        is_vue_component_options_object,
        vue_casing::{
            camel_case, is_camel_case, is_kebab_case, is_pascal_case, kebab_case, pascal_case,
        },
    },
};

fn component_options_name_casing_diagnostic(
    component: &str,
    case_type: &str,
    span: Span,
) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Component name \"{component}\" is not {case_type}."))
        .with_label(span)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[expect(clippy::enum_variant_names)]
enum CaseType {
    /// Enforce PascalCase component names (autofixable).
    #[default]
    #[serde(rename = "PascalCase")]
    PascalCase,
    /// Enforce kebab-case component names.
    #[serde(rename = "kebab-case")]
    KebabCase,
    /// Enforce camelCase component names.
    #[serde(rename = "camelCase")]
    CamelCase,
}

impl CaseType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::PascalCase => "PascalCase",
            Self::KebabCase => "kebab-case",
            Self::CamelCase => "camelCase",
        }
    }

    fn matches(self, name: &str) -> bool {
        let js_str = JSStr::from(name);
        match self {
            Self::PascalCase => is_pascal_case(js_str),
            Self::KebabCase => is_kebab_case(js_str),
            Self::CamelCase => is_camel_case(js_str),
        }
    }

    fn convert(self, name: &str) -> String {
        match self {
            Self::PascalCase => pascal_case(name),
            Self::KebabCase => kebab_case(name),
            Self::CamelCase => camel_case(name),
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct ComponentOptionsNameCasing(CaseType);

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Enforce the casing of component names in `components` options.
    ///
    /// ### Why is this bad?
    ///
    /// Inconsistent casing in `components` options makes component registration harder to scan.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   components: {
    ///     'my-component': MyComponent,
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   components: {
    ///     MyComponent,
    ///   },
    /// })
    /// ```
    ComponentOptionsNameCasing,
    vue,
    style,
    conditional_fix_suggestion,
    config = CaseType,
    version = "next",
    short_description = "Enforce the casing of component name in `components` options.",
);

impl Rule for ComponentOptionsNameCasing {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        DefaultRuleConfig::<Self>::from_value(value).map(DefaultRuleConfig::into_inner)
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        let AstKind::ObjectExpression(obj) = node.kind() else {
            return;
        };
        if !is_vue_component_options_object(node, ctx) {
            return;
        }
        let Some(components_obj) = obj.properties.iter().find_map(|prop| {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return None;
            };
            if !prop.key.is_specific_static_name("components") {
                return None;
            }
            match prop.value.get_inner_expression() {
                Expression::ObjectExpression(inner) => Some(inner),
                _ => None,
            }
        }) else {
            return;
        };

        let case_type = self.0;
        let can_autofix = case_type == CaseType::PascalCase;

        for prop_kind in &components_obj.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                continue;
            };
            let Some(name) = get_options_component_name(&prop.key) else {
                continue;
            };
            if case_type.matches(&name) {
                continue;
            }

            let diagnostic = component_options_name_casing_diagnostic(
                &name,
                case_type.as_str(),
                prop.key.span(),
            );
            let converted = case_type.convert(&name);
            let replacement_key =
                if case_type == CaseType::KebabCase { format!("'{converted}'") } else { converted };

            if can_autofix {
                ctx.diagnostic_with_fix(diagnostic, |fixer| {
                    replace_property(fixer, ctx, prop, &replacement_key, &name)
                });
            } else {
                ctx.diagnostic_with_suggestion(diagnostic, |fixer| {
                    replace_property(fixer, ctx, prop, &replacement_key, &name)
                });
            }
        }
    }
}

fn get_options_component_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::StaticStringLiteral(lit) | PropertyKey::StringLiteral(lit) => {
            lit.value.as_str().map(str::to_owned)
        }
        PropertyKey::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
            tpl.single_quasi().and_then(|q| q.as_str().map(str::to_owned))
        }
        _ => None,
    }
}

fn replace_property<'a>(
    fixer: RuleFixer<'_, 'a>,
    ctx: &LintContext<'a>,
    prop: &ObjectProperty<'a>,
    text: &str,
    name: &str,
) -> RuleFix {
    if prop.shorthand {
        return fixer.replace(prop.span, format!("{text}: {name}"));
    }
    let key_span = prop.key.span();
    if prop.key.is_expression() && is_string_key(&prop.key) {
        // Remove the surrounding `[` and `]` around a computed string literal key.
        let source = ctx.source_text();
        let before = &source[prop.span.start as usize..key_span.start as usize];
        let after = &source[key_span.end as usize..prop.span.end as usize];
        if let (Some(open_rel), Some(close_rel)) = (before.rfind('['), after.find(']')) {
            let full_start = prop.span.start + u32::try_from(open_rel).unwrap_or(0);
            let full_end = key_span.end + u32::try_from(close_rel + 1).unwrap_or(0);
            return fixer.replace(Span::new(full_start, full_end), text.to_string());
        }
    }
    fixer.replace(key_span, text.to_string())
}

fn is_string_key(key: &PropertyKey<'_>) -> bool {
    matches!(
        key,
        PropertyKey::StaticStringLiteral(_)
            | PropertyKey::StringLiteral(_)
            | PropertyKey::TemplateLiteral(_)
    )
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        ("export default defineComponent({ components: { MyComp } })", None),
        (
            "export default defineComponent({ components: { 'my-comp': MyComp } })",
            Some(serde_json::json!(["kebab-case"])),
        ),
    ];

    let fail = vec![
        ("export default defineComponent({ components: { 'my-comp': MyComp } })", None),
        ("export default defineComponent({ components: { myComp } })", None),
        ("export default defineComponent({ components: { ['my-comp']: MyComp } })", None),
    ];

    let fix = vec![
        (
            "export default defineComponent({ components: { 'my-comp': MyComp } })",
            "export default defineComponent({ components: { MyComp: MyComp } })",
            None,
        ),
        (
            "export default defineComponent({ components: { myComp } })",
            "export default defineComponent({ components: { MyComp: myComp } })",
            None,
        ),
        (
            "export default defineComponent({ components: { ['my-comp']: MyComp } })",
            "export default defineComponent({ components: { MyComp: MyComp } })",
            None,
        ),
    ];

    Tester::new(ComponentOptionsNameCasing::NAME, ComponentOptionsNameCasing::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
