use oxc_ast::{
    AstKind, StaticPropertyName,
    ast::{
        ArrayExpression, CallExpression, Expression, ObjectExpression, PropertyKey, TSSignature,
    },
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};

use crate::{
    AstNode,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::Rule,
    utils::{
        for_each_define_props_type_signature, is_vue_component_options_object,
        vue_casing::kebab_case,
    },
};

/// Reserved attribute names in Vue 3 that cannot be used as prop names.
const RESERVED_PROPS: &[&str] = &["key", "ref"];

fn no_reserved_props_diagnostic(prop_name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!(
        "'{prop_name}' is a reserved attribute and cannot be used as props."
    ))
    .with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct NoReservedProps;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow reserved attribute names (`key`, `ref`) from being used as prop
    /// names.
    ///
    /// ### Why is this bad?
    ///
    /// Vue 3 reserves `key` and `ref` for internal component handling. Declaring
    /// a prop with one of these names collides with the framework's own handling
    /// and breaks the component.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <script>
    /// export default {
    ///   props: {
    ///     ref: String,
    ///     key: String,
    ///   }
    /// }
    /// </script>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <script>
    /// export default {
    ///   props: {
    ///     foo: String,
    ///   }
    /// }
    /// </script>
    /// ```
    NoReservedProps,
    vue,
    correctness,
    recommended,
    version = "1.69.0",
    short_description =
        "Disallow reserved attribute names (`key`, `ref`) from being used as prop names.",
);

impl Rule for NoReservedProps {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::CallExpression(call) => Self::check_define_props(call, ctx),
            AstKind::ObjectProperty(prop) => {
                if !prop.key.is_specific_static_name("props") {
                    return;
                }
                let parent = ctx.nodes().parent_node(node.id());
                if !is_vue_component_options_object(parent, ctx) {
                    return;
                }
                match prop.value.get_inner_expression() {
                    Expression::ArrayExpression(arr) => Self::check_array_props(arr, ctx),
                    Expression::ObjectExpression(obj) => Self::check_object_props(obj, ctx),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn should_run(&self, ctx: &crate::context::ContextHost) -> bool {
        ctx.file_extension().is_some_and(|ext| ext == "vue")
    }
}

impl NoReservedProps {
    fn is_reserved(name: &str) -> bool {
        RESERVED_PROPS.contains(&name)
    }

    fn report(name: &str, span: Span, ctx: &LintContext) {
        if Self::is_reserved(name) {
            ctx.diagnostic(no_reserved_props_diagnostic(&kebab_case(name), span));
        }
    }

    /// `props: ['ref', `key`]` — array declaration.
    fn check_array_props<'a>(arr: &ArrayExpression<'a>, ctx: &LintContext<'a>) {
        for elem in &arr.elements {
            let Some(expr) = elem.as_expression() else { continue };
            let (name, span): (Option<&str>, Span) = match expr.get_inner_expression() {
                Expression::StringLiteral(lit) => (lit.value.as_str(), lit.span),
                Expression::TemplateLiteral(tpl) => match tpl.single_quasi() {
                    Some(quasi) => (quasi.as_str(), tpl.span),
                    None => continue,
                },
                _ => continue,
            };
            let Some(name) = name else {
                continue;
            };
            Self::report(name, span, ctx);
        }
    }

    /// `props: { ref: String }` — object declaration.
    fn check_object_props<'a>(obj: &ObjectExpression<'a>, ctx: &LintContext<'a>) {
        for prop_kind in &obj.properties {
            let Some(name) = prop_kind
                .key()
                .and_then(PropertyKey::static_name)
                .and_then(StaticPropertyName::into_cow_str)
            else {
                continue;
            };
            let span = prop_kind.key().map_or_else(|| prop_kind.span(), oxc_span::GetSpan::span);
            Self::report(&name, span, ctx);
        }
    }

    /// `<script setup>` `defineProps(...)` — counterpart of upstream `onDefinePropsEnter`.
    fn check_define_props<'a>(call: &CallExpression<'a>, ctx: &LintContext<'a>) {
        if ctx.frameworks_options() != FrameworkOptions::VueSetup {
            return;
        }
        if !call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineProps") {
            return;
        }

        // Runtime declaration: `defineProps([...])` / `defineProps({...})`.
        if let Some(arg) = call.arguments.first().and_then(|arg| arg.as_expression()) {
            match arg.get_inner_expression() {
                Expression::ArrayExpression(arr) => Self::check_array_props(arr, ctx),
                Expression::ObjectExpression(obj) => Self::check_object_props(obj, ctx),
                _ => {}
            }
            return;
        }

        // Type-only declaration: `defineProps<T>()`.
        if let Some(type_args) = call.type_arguments.as_ref()
            && let Some(first) = type_args.params.first()
        {
            for_each_define_props_type_signature(first, ctx, &mut |sig| {
                Self::check_signature(sig, ctx);
            });
        }
    }

    fn check_signature<'a>(sig: &TSSignature<'a>, ctx: &LintContext<'a>) {
        let key = match sig {
            TSSignature::TSPropertySignature(prop) => &prop.key,
            TSSignature::TSMethodSignature(method) => &method.key,
            _ => return,
        };
        let Some(name) = key.static_name().and_then(StaticPropertyName::into_cow_str) else {
            return;
        };
        Self::report(&name, key.span(), ctx);
    }
}

#[test]
fn test() {
    use std::path::PathBuf;

    use crate::tester::Tester;

    let pass = vec![
        (
            "
            <script>
            export default {
              props: {
                foo: String
              }
            }
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script>
            export default {
              props: ['foo']
            }
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup>
            defineProps({ foo: String })
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup>
            defineProps(['foo'])
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup lang=\"ts\">
            interface Props {
              foo: String
            }
            defineProps<Props>()
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script>
            export default {
              data() {
                return {
                  ref: ''
                }
              }
            }
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup lang=\"ts\">
            interface Props {
              is: string,
              slot: string,
              \"slot-scope\": string,
            }
            defineProps<Props>()
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
    ];

    let fail = vec![
        (
            "
            <script>
            export default {
              props: {
                ref: String,
                key: String,
                is: String,
                slot: String,
                \"slot-scope\": String,
              }
            }
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script>
            export default {
              props: [
                'ref',
                'key',
                'is',
                'slot',
                \"slot-scope\",
                \"slotScope\",
                'class',
                `style`
              ]
            }
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup>
            defineProps({
              ref: String,
              key: String,
              is: String,
              slot: String,
              \"slot-scope\": String,
            })
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup>
            defineProps([
              'ref',
              'key',
              'is',
              'slot',
              \"slot-scope\",
            ])
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script setup lang=\"ts\">
            interface Props {
              ref: string,
              key: string,
              is: string,
              slot: string,
              \"slot-scope\": string,
            }
            defineProps<Props>()
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        // oxc-specific: component forms other than `export default` are also
        // detected via the shared `is_vue_component_options_object` helper.
        (
            "
            <script>
            defineComponent({
              props: {
                ref: String,
              }
            })
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
        (
            "
            <script>
            Vue.component('foo', {
              props: ['key']
            })
            </script>
            ",
            None,
            None,
            Some(PathBuf::from("test.vue")),
        ),
    ];

    Tester::new(NoReservedProps::NAME, NoReservedProps::PLUGIN, pass, fail).test_and_snapshot();
}
