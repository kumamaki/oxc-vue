use oxc_ast::{
    AstKind,
    ast::{Expression, ObjectExpression, ObjectPropertyKind},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::Span;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    rule::{DefaultRuleConfig, Rule},
    utils::{
        is_vue_component_options_object_excluding_instance,
        vue_casing::{kebab_case, pascal_case},
    },
};

fn match_component_import_name_diagnostic(
    imported_name: &str,
    expected_names: &str,
    span: Span,
) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!(
        "Component alias {imported_name} should be one of: {expected_names}."
    ))
    .with_label(span)
}

#[derive(Debug, Default, Clone, JsonSchema, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MatchComponentImportName {
    /// Ignore mismatches when the expected PascalCase name is already declared in the file.
    ignore_conflicting_names: bool,
}

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require the registered component name in `components` to match the imported component identifier name.
    ///
    /// ### Why is this bad?
    ///
    /// Registering an imported component under a different alias makes it harder to trace components between templates and imports.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <script>
    /// import Foo from './Foo.vue'
    /// export default {
    ///   components: {
    ///     Bar: Foo,
    ///   },
    /// }
    /// </script>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <script>
    /// import Foo from './Foo.vue'
    /// export default {
    ///   components: {
    ///     Foo,
    ///   },
    /// }
    /// </script>
    /// ```
    MatchComponentImportName,
    vue,
    restriction,
    config = MatchComponentImportName,
    version = "next",
    short_description =
        "Require the registered component name to match the imported component name.",
);

impl Rule for MatchComponentImportName {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        DefaultRuleConfig::<Self>::from_value(value).map(DefaultRuleConfig::into_inner)
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        let AstKind::ObjectExpression(obj) = node.kind() else {
            return;
        };
        if !is_vue_component_options_object_excluding_instance(node, ctx) {
            return;
        }
        self.check_components_option(node, obj, ctx);
    }
}

impl MatchComponentImportName {
    fn check_components_option(
        &self,
        node: &AstNode<'_>,
        obj: &ObjectExpression<'_>,
        ctx: &LintContext<'_>,
    ) {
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

        for prop_kind in &components_obj.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                continue;
            };
            if prop.key.is_expression() {
                continue;
            }
            let Expression::Identifier(ident) = &prop.value else {
                continue;
            };
            let imported_name = prop
                .key
                .static_name()
                .and_then(|name| name.as_str().map(str::to_owned))
                .unwrap_or_default();
            let expected_pascal = pascal_case(ident.name.as_str());
            let expected_kebab = kebab_case(ident.name.as_str());
            if imported_name == expected_pascal || imported_name == expected_kebab {
                continue;
            }
            if self.ignore_conflicting_names && is_conflicting_name(ctx, node, &imported_name) {
                continue;
            }
            let expected = format!("{expected_pascal}, {expected_kebab}");
            ctx.diagnostic(match_component_import_name_diagnostic(
                &imported_name,
                &expected,
                prop.span,
            ));
        }
    }
}

fn is_conflicting_name(ctx: &LintContext<'_>, node: &AstNode<'_>, registered_name: &str) -> bool {
    let name = pascal_case(registered_name);
    if registered_name != name && registered_name != kebab_case(&name) {
        return false;
    }
    ctx.scoping().find_binding(node.scope_id(), name.as_str().into()).is_some()
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        (
            r#"
            import Foo from './Foo.vue'
            export default defineComponent({
              components: {
                Foo,
                'foo-bar': FooBar,
              }
            })
            "#,
            None,
        ),
        (
            r#"
            import FooComponent from './Foo.vue'
            const Foo = 1
            export default defineComponent({
              components: {
                Foo: FooComponent,
              }
            })
            "#,
            Some(serde_json::json!([{ "ignoreConflictingNames": true }])),
        ),
    ];

    let fail = vec![
        (
            r#"
            import Foo from './Foo.vue'
            export default defineComponent({
              components: {
                Bar: Foo,
              }
            })
            "#,
            None,
        ),
        (
            r#"
            import FooComponent from './Foo.vue'
            const Foo = 1
            export default defineComponent({
              components: {
                Foo: FooComponent,
              }
            })
            "#,
            None,
        ),
    ];

    Tester::new(MatchComponentImportName::NAME, MatchComponentImportName::PLUGIN, pass, fail)
        .test();
}
