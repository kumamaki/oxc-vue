use oxc_ast::{
    AstKind,
    ast::{
        ArrayExpression, ArrayExpressionElement, Expression, ObjectExpression, ObjectPropertyKind,
    },
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};

use crate::{
    AstNode, context::LintContext, frameworks::FrameworkOptions, rule::Rule,
    utils::is_vue_component_options_object,
};

fn boolean_first_diagnostic(span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn("Type `Boolean` should be first in prop types.").with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct PreferPropTypeBooleanFirst;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Enforce that `Boolean` comes first when a prop declares multiple constructor types.
    ///
    /// ### Why is this bad?
    ///
    /// Vue casts empty boolean attributes (`<Comp prop />`) to `true` only when `Boolean` precedes `String`.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     disabled: [String, Boolean],
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     disabled: [Boolean, String],
    ///   },
    /// })
    /// ```
    PreferPropTypeBooleanFirst,
    vue,
    restriction,
    suggestion,
    version = "next",
    short_description = "Enforce `Boolean` comes first in component prop types.",
);

impl Rule for PreferPropTypeBooleanFirst {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if !is_vue_component_options_object(node, ctx) {
                    return;
                }
                let Some(props_obj) = obj.properties.iter().find_map(|prop_kind| {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                        return None;
                    };
                    if !prop.key.is_specific_static_name("props") {
                        return None;
                    }
                    match prop.value.get_inner_expression() {
                        Expression::ObjectExpression(inner) => Some(inner),
                        _ => None,
                    }
                }) else {
                    return;
                };
                check_props_object(props_obj, ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && call
                        .callee
                        .get_identifier_reference()
                        .is_some_and(|id| id.name == "defineProps") =>
            {
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression())
                    && let Expression::ObjectExpression(props_obj) = arg.get_inner_expression()
                {
                    check_props_object(props_obj, ctx);
                }
            }
            _ => {}
        }
    }
}

fn check_props_object(props_obj: &ObjectExpression<'_>, ctx: &LintContext<'_>) {
    for prop_kind in &props_obj.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
            continue;
        };
        match prop.value.get_inner_expression() {
            Expression::ArrayExpression(arr) => check_array(arr, ctx),
            Expression::ObjectExpression(def_obj) => {
                if let Some(Expression::ArrayExpression(arr)) =
                    def_obj.properties.iter().find_map(|inner_kind| {
                        let ObjectPropertyKind::ObjectProperty(inner) = inner_kind else {
                            return None;
                        };
                        inner
                            .key
                            .is_specific_static_name("type")
                            .then_some(inner.value.get_inner_expression())
                    })
                {
                    check_array(arr, ctx);
                }
            }
            _ => {}
        }
    }
}

fn check_array(arr: &ArrayExpression<'_>, ctx: &LintContext<'_>) {
    let Some((bool_idx, bool_span)) = arr.elements.iter().enumerate().find_map(|(idx, elem)| {
        let expr = elem.as_expression()?;
        if let Expression::Identifier(id) = expr.get_inner_expression()
            && id.name == "Boolean"
        {
            Some((idx, expr.span()))
        } else {
            None
        }
    }) else {
        return;
    };

    if bool_idx == 0 {
        return;
    }

    let mut parts = vec!["Boolean"];
    for (idx, elem) in arr.elements.iter().enumerate() {
        if idx == bool_idx || matches!(elem, ArrayExpressionElement::Elision(_)) {
            continue;
        }
        parts.push(ctx.source_range(elem.span()));
    }
    let replacement = format!("[{}]", parts.join(", "));
    ctx.diagnostic_with_suggestion(boolean_first_diagnostic(bool_span), |fixer| {
        fixer.replace(arr.span, replacement)
    });
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        "export default defineComponent({ props: { foo: [Boolean, String] } })",
        "export default defineComponent({ props: { foo: { type: [Boolean, Number] } } })",
    ];
    let fail = vec![
        "export default defineComponent({ props: { foo: [String, Boolean] } })",
        "export default defineComponent({ props: { foo: { type: [String, Boolean] } } })",
    ];
    let fix = vec![(
        "export default defineComponent({ props: { foo: [String, Boolean] } })",
        "export default defineComponent({ props: { foo: [Boolean, String] } })",
    )];

    Tester::new(PreferPropTypeBooleanFirst::NAME, PreferPropTypeBooleanFirst::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
