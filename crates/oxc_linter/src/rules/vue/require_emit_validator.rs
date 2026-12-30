use oxc_ast::{
    AstKind,
    ast::{ArrayExpressionElement, Expression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};

use crate::{
    AstNode, context::LintContext, frameworks::FrameworkOptions, rule::Rule,
    utils::is_vue_component_options_object,
};

fn missing_validator_diagnostic(name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Emit \"{name}\" should define at least its validator function."))
        .with_label(span)
}

fn skipped_validator_diagnostic(name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!(
        "Emit \"{name}\" should not skip validation, or you may define a validator function with no parameters."
    ))
    .with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct RequireEmitValidator;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require type definitions or validator functions in Vue component `emits`.
    ///
    /// ### Why is this bad?
    ///
    /// Declaring emits without validators skips payload validation and self-documentation.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   emits: ['foo'],
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   emits: {
    ///     foo: () => true,
    ///   },
    /// })
    /// ```
    RequireEmitValidator,
    vue,
    restriction,
    suggestion,
    version = "next",
    short_description = "Require type definitions in emits.",
);

impl Rule for RequireEmitValidator {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if !is_vue_component_options_object(node, ctx) {
                    return;
                }
                let Some(emits_expr) = obj.properties.iter().find_map(|prop_kind| {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                        return None;
                    };
                    prop.key.is_specific_static_name("emits").then_some(&prop.value)
                }) else {
                    return;
                };
                check_emits_expression(emits_expr.get_inner_expression(), ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && call
                        .callee
                        .get_identifier_reference()
                        .is_some_and(|id| id.name == "defineEmits") =>
            {
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression()) {
                    check_emits_expression(arg.get_inner_expression(), ctx);
                }
            }
            _ => {}
        }
    }
}

fn check_emits_expression(expr: &Expression<'_>, ctx: &LintContext<'_>) {
    match expr {
        Expression::ArrayExpression(arr) => {
            for elem in &arr.elements {
                let Some(item_expr) = elem.as_expression() else {
                    continue;
                };
                if matches!(elem, ArrayExpressionElement::SpreadElement(_)) {
                    continue;
                }
                let name = extract_array_emit_name(item_expr);
                ctx.diagnostic(missing_validator_diagnostic(&name, item_expr.span()));
            }
        }
        Expression::ObjectExpression(obj) => {
            for prop_kind in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                    continue;
                };
                let value = prop.value.get_inner_expression();
                if matches!(
                    value,
                    Expression::ArrowFunctionExpression(_)
                        | Expression::FunctionExpression(_)
                        | Expression::Identifier(_)
                ) {
                    continue;
                }
                let name = prop
                    .key
                    .static_name()
                    .and_then(|n| n.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "Unknown emit".to_string());
                if matches!(value, Expression::NullLiteral(_)) {
                    ctx.diagnostic_with_suggestion(
                        skipped_validator_diagnostic(&name, prop.span),
                        |fixer| fixer.replace(value.span(), "() => true"),
                    );
                } else {
                    ctx.diagnostic(missing_validator_diagnostic(&name, prop.span));
                }
            }
        }
        _ => {}
    }
}

fn extract_array_emit_name(expr: &Expression<'_>) -> String {
    match expr.get_inner_expression() {
        Expression::StringLiteral(lit) => {
            lit.value.as_str().map_or_else(|| "Unknown emit".to_string(), str::to_owned)
        }
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => tpl
            .single_quasi()
            .and_then(|q| q.as_str().map(str::to_owned))
            .unwrap_or_else(|| "Unknown emit".to_string()),
        Expression::Identifier(id) => id.name.to_string(),
        _ => "Unknown emit".to_string(),
    }
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        "export default defineComponent({ emits: { foo: () => true } })",
        "export default defineComponent({ emits: { foo() { return true } } })",
        "export default defineComponent({ emits: { foo: validator } })",
    ];

    let fail = vec![
        "export default defineComponent({ emits: ['foo'] })",
        "export default defineComponent({ emits: { foo: null } })",
        "export default defineComponent({ emits: { foo: 123 } })",
    ];

    let fix = vec![(
        "export default defineComponent({ emits: { foo: null } })",
        "export default defineComponent({ emits: { foo: () => true } })",
    )];

    Tester::new(RequireEmitValidator::NAME, RequireEmitValidator::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
