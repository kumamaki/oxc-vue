use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::Span;

use crate::{AstNode, context::LintContext, frameworks::FrameworkOptions, rule::Rule};

fn no_define_model_default_diagnostic(name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Unexpected default value for the \"{name}\" model."))
        .with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct NoDefineModelDefault;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow setting a `default` option in `defineModel()`.
    ///
    /// ### Why is this bad?
    ///
    /// Default values in `defineModel()` can cause desynchronization between parent and child when the parent omits the prop.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <script setup>
    /// const model = defineModel({ default: 'foo' })
    /// </script>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <script setup>
    /// const model = defineModel({ type: String })
    /// </script>
    /// ```
    NoDefineModelDefault,
    vue,
    restriction,
    version = "next",
    short_description = "Disallow default values in `defineModel`.",
);

impl Rule for NoDefineModelDefault {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        if ctx.frameworks_options() != FrameworkOptions::VueSetup {
            return;
        }
        let AstKind::CallExpression(call) = node.kind() else {
            return;
        };
        if !call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineModel") {
            return;
        }

        // `defineModel(options)` or `defineModel('name', options)`
        let (model_name, options_arg) = match (
            call.arguments.first().and_then(|a| a.as_expression()),
            call.arguments.get(1).and_then(|a| a.as_expression()),
        ) {
            (Some(first), Some(second)) => {
                let name = extract_string_value(first).unwrap_or_else(|| "modelValue".to_string());
                (name, Some(second))
            }
            (Some(first), None) => {
                if extract_string_value(first).is_some() {
                    return;
                }
                ("modelValue".to_string(), Some(first))
            }
            _ => return,
        };

        let Some(options_expr) = options_arg.map(Expression::get_inner_expression) else {
            return;
        };
        let Expression::ObjectExpression(options_obj) = options_expr else {
            return;
        };

        for prop_kind in &options_obj.properties {
            let (is_default, span) = match prop_kind {
                ObjectPropertyKind::ObjectProperty(prop) => {
                    (prop.key.is_specific_static_name("default"), prop.span)
                }
                ObjectPropertyKind::MethodProperty(method) => {
                    (method.key.is_specific_static_name("default"), method.span)
                }
                ObjectPropertyKind::SpreadProperty(_) => continue,
            };
            if is_default {
                ctx.diagnostic(no_define_model_default_diagnostic(&model_name, span));
                return;
            }
        }
    }
}

fn extract_string_value(expr: &Expression<'_>) -> Option<String> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(lit) => lit.value.as_str().map(str::to_owned),
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
            tpl.single_quasi().and_then(|q| q.as_str().map(str::to_owned))
        }
        _ => None,
    }
}

#[test]
fn test() {
    use std::path::PathBuf;

    use crate::tester::Tester;

    let pass = vec![
        (
            "<script setup>const m = defineModel()</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
        (
            "<script setup>const m = defineModel('title', { type: String })</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];
    let fail = vec![
        (
            "<script setup>const m = defineModel({ default: 'foo' })</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
        (
            "<script setup>const m = defineModel('title', { default: 'foo' })</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];

    Tester::new(NoDefineModelDefault::NAME, NoDefineModelDefault::PLUGIN, pass, fail).test();
}
