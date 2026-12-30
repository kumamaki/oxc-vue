use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::Span;

use crate::{AstNode, context::LintContext, rule::Rule, utils::is_vue_component_options_object};

fn invalid_model_key_diagnostic(name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Invalid key '{name}' in model option.")).with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct ValidModelDefinition;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require valid keys (`prop` and `event`) in Vue 2's `model` component option.
    ///
    /// ### Why is this bad?
    ///
    /// Vue's `model` option only recognizes `prop` and `event`; any other key is silently ignored.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   model: {
    ///     props: 'checked',
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   model: {
    ///     prop: 'checked',
    ///     event: 'change',
    ///   },
    /// })
    /// ```
    ValidModelDefinition,
    vue,
    correctness,
    version = "next",
    short_description = "Require valid keys in model option.",
);

impl Rule for ValidModelDefinition {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        let AstKind::ObjectExpression(obj) = node.kind() else {
            return;
        };
        if !is_vue_component_options_object(node, ctx) {
            return;
        }
        let Some(model_obj) = obj.properties.iter().find_map(|prop_kind| {
            let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                return None;
            };
            if !prop.key.is_specific_static_name("model") {
                return None;
            }
            match prop.value.get_inner_expression() {
                Expression::ObjectExpression(inner) => Some(inner),
                _ => None,
            }
        }) else {
            return;
        };

        for prop_kind in &model_obj.properties {
            let (key, span) = match prop_kind {
                ObjectPropertyKind::ObjectProperty(prop) => (&prop.key, prop.span),
                ObjectPropertyKind::MethodProperty(method) => (&method.key, method.span),
                ObjectPropertyKind::SpreadProperty(_) => continue,
            };
            let Some(name) = key.static_name().and_then(|n| n.as_str().map(str::to_owned)) else {
                continue;
            };
            if !matches!(name.as_str(), "prop" | "event") {
                ctx.diagnostic(invalid_model_key_diagnostic(&name, span));
            }
        }
    }
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass =
        vec!["export default defineComponent({ model: { prop: 'checked', event: 'change' } })"];
    let fail = vec!["export default defineComponent({ model: { props: 'checked' } })"];

    Tester::new(ValidModelDefinition::NAME, ValidModelDefinition::PLUGIN, pass, fail).test();
}
