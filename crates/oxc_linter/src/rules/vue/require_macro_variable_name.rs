use oxc_ast::{
    AstKind,
    ast::{BindingPattern, Expression},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::Span;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::{DefaultRuleConfig, Rule},
};

fn require_macro_variable_name_diagnostic(
    macro_name: &str,
    expected_name: &str,
    span: Span,
) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!(
        "The variable name of \"{macro_name}\" must be \"{expected_name}\"."
    ))
    .with_label(span)
}

fn default_define_props() -> String {
    "props".to_string()
}

fn default_define_emits() -> String {
    "emit".to_string()
}

fn default_define_slots() -> String {
    "slots".to_string()
}

fn default_use_slots() -> String {
    "slots".to_string()
}

fn default_use_attrs() -> String {
    "attrs".to_string()
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequireMacroVariableNameConfig {
    #[serde(default = "default_define_props")]
    define_props: String,
    #[serde(default = "default_define_emits")]
    define_emits: String,
    #[serde(default = "default_define_slots")]
    define_slots: String,
    #[serde(default = "default_use_slots")]
    use_slots: String,
    #[serde(default = "default_use_attrs")]
    use_attrs: String,
}

impl Default for RequireMacroVariableNameConfig {
    fn default() -> Self {
        Self {
            define_props: default_define_props(),
            define_emits: default_define_emits(),
            define_slots: default_define_slots(),
            use_slots: default_use_slots(),
            use_attrs: default_use_attrs(),
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct RequireMacroVariableName(Box<RequireMacroVariableNameConfig>);

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require consistent variable names for Vue `<script setup>` compiler macros and helpers.
    ///
    /// ### Why is this bad?
    ///
    /// Inconsistent variable names for `defineProps`, `defineEmits`, `defineSlots`, `useSlots`, and `useAttrs` hurt readability across components.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <script setup>
    /// const p = defineProps()
    /// </script>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <script setup>
    /// const props = defineProps()
    /// </script>
    /// ```
    RequireMacroVariableName,
    vue,
    style,
    suggestion,
    config = RequireMacroVariableNameConfig,
    version = "next",
    short_description = "Require a certain macro variable name.",
);

impl Rule for RequireMacroVariableName {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        DefaultRuleConfig::<Self>::from_value(value).map(DefaultRuleConfig::into_inner)
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        if ctx.frameworks_options() != FrameworkOptions::VueSetup {
            return;
        }
        let AstKind::VariableDeclarator(decl) = node.kind() else {
            return;
        };
        let Some(Expression::CallExpression(call)) = decl.init.as_ref() else {
            return;
        };
        let Some(callee_ident) = call.callee.get_identifier_reference() else {
            return;
        };
        let (macro_name, expected_name) = match callee_ident.name.as_str() {
            "defineProps" | "withDefaults" => ("defineProps", self.0.define_props.as_str()),
            "defineEmits" => ("defineEmits", self.0.define_emits.as_str()),
            "defineSlots" => ("defineSlots", self.0.define_slots.as_str()),
            "useSlots" => ("useSlots", self.0.use_slots.as_str()),
            "useAttrs" => ("useAttrs", self.0.use_attrs.as_str()),
            _ => return,
        };
        let BindingPattern::BindingIdentifier(binding_id) = &decl.id else {
            return;
        };
        if binding_id.name.as_str() != expected_name {
            ctx.diagnostic_with_suggestion(
                require_macro_variable_name_diagnostic(macro_name, expected_name, binding_id.span),
                |fixer| fixer.replace(binding_id.span, expected_name.to_string()),
            );
        }
    }
}

#[test]
fn test() {
    use std::path::PathBuf;

    use crate::tester::Tester;

    let pass = vec![
        (
            "<script setup>const props = defineProps()</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
        (
            "<script setup>const myProps = defineProps()</script>",
            Some(serde_json::json!([{ "defineProps": "myProps" }])),
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];
    let fail = vec![(
        "<script setup>const p = defineProps()</script>",
        None,
        None,
        Some(PathBuf::from("A.vue")),
    )];
    let fix = vec![(
        "<script setup>const p = defineProps()</script>",
        "<script setup>const props = defineProps()</script>",
        None,
        Some(PathBuf::from("A.vue")),
    )];

    Tester::new(RequireMacroVariableName::NAME, RequireMacroVariableName::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
