use oxc_ast::{
    AstKind, Comment,
    ast::{ArrayExpressionElement, Expression, ObjectPropertyKind, TSSignature},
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
    utils::{for_each_define_props_type_signature, is_vue_component_options_object},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
enum CommentType {
    /// Require a JSDoc comment (`/** ... */`).
    #[default]
    #[serde(rename = "JSDoc")]
    JsDoc,
    /// Require a single-line comment (`// ...`).
    #[serde(rename = "line")]
    Line,
    /// Require a non-JSDoc block comment (`/* ... */`).
    #[serde(rename = "block")]
    Block,
    /// Accept any comment kind.
    #[serde(rename = "any")]
    Any,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequirePropComment {
    /// Required comment style (`"JSDoc"`, `"line"`, `"block"`, or `"any"`).
    #[serde(rename = "type")]
    comment_type: CommentType,
}

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require every Vue component prop to be preceded by a comment.
    ///
    /// ### Why is this bad?
    ///
    /// Documenting props clarifies the component's public API for consumers.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     foo: String,
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     /** The foo label. */
    ///     foo: String,
    ///   },
    /// })
    /// ```
    RequirePropComment,
    vue,
    restriction,
    config = RequirePropComment,
    version = "next",
    short_description = "Require props to have a comment.",
);

impl Rule for RequirePropComment {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        DefaultRuleConfig::<Self>::from_value(value).map(DefaultRuleConfig::into_inner)
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if !is_vue_component_options_object(node, ctx) {
                    return;
                }
                let Some(props_expr) = obj.properties.iter().find_map(|prop_kind| {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                        return None;
                    };
                    prop.key.is_specific_static_name("props").then_some(&prop.value)
                }) else {
                    return;
                };
                self.check_runtime_props(props_expr.get_inner_expression(), ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && call
                        .callee
                        .get_identifier_reference()
                        .is_some_and(|id| id.name == "defineProps") =>
            {
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression()) {
                    self.check_runtime_props(arg.get_inner_expression(), ctx);
                } else if let Some(type_args) = &call.type_arguments
                    && let Some(first_type) = type_args.params.first()
                {
                    for_each_define_props_type_signature(first_type, ctx, &mut |sig| {
                        let TSSignature::TSPropertySignature(prop_sig) = sig else {
                            return;
                        };
                        let Some(name) =
                            prop_sig.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                        else {
                            return;
                        };
                        self.verify_prop(&name, prop_sig.span, ctx);
                    });
                }
            }
            _ => {}
        }
    }
}

impl RequirePropComment {
    fn check_runtime_props(&self, expr: &Expression<'_>, ctx: &LintContext<'_>) {
        match expr {
            Expression::ArrayExpression(arr) => {
                for elem in &arr.elements {
                    if matches!(elem, ArrayExpressionElement::SpreadElement(_)) {
                        continue;
                    }
                    let Some(item) = elem.as_expression() else {
                        continue;
                    };
                    let name = match item.get_inner_expression() {
                        Expression::StringLiteral(lit) => lit.value.as_str().map(str::to_owned),
                        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
                            tpl.single_quasi().and_then(|q| q.as_str().map(str::to_owned))
                        }
                        _ => None,
                    };
                    if let Some(name) = name {
                        self.verify_prop(&name, item.span(), ctx);
                    }
                }
            }
            Expression::ObjectExpression(obj) => {
                for prop_kind in &obj.properties {
                    let (key, span) = match prop_kind {
                        ObjectPropertyKind::ObjectProperty(prop) => (&prop.key, prop.span),
                        ObjectPropertyKind::MethodProperty(method) => (&method.key, method.span),
                        ObjectPropertyKind::SpreadProperty(_) => continue,
                    };
                    let Some(name) = key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    else {
                        continue;
                    };
                    self.verify_prop(&name, span, ctx);
                }
            }
            _ => {}
        }
    }

    fn verify_prop(&self, name: &str, span: Span, ctx: &LintContext<'_>) {
        let last_comment = last_preceding_comment(ctx, span.start);
        let ok = match (self.comment_type, last_comment) {
            (CommentType::Any, Some(_)) => true,
            (CommentType::Line, Some(c)) => c.is_line(),
            (CommentType::Block, Some(c)) => is_non_jsdoc_block_comment(c, ctx),
            (CommentType::JsDoc, Some(c)) => is_jsdoc_comment(c, ctx),
            (_, None) => false,
        };
        if ok {
            return;
        }
        let message = match self.comment_type {
            CommentType::Any => format!("The \"{name}\" property should have a comment."),
            CommentType::Line => format!("The \"{name}\" property should have a line comment."),
            CommentType::Block => format!("The \"{name}\" property should have a block comment."),
            CommentType::JsDoc => format!("The \"{name}\" property should have a JSDoc comment."),
        };
        ctx.diagnostic(OxcDiagnostic::warn(message).with_label(span));
    }
}

fn last_preceding_comment<'a>(ctx: &'a LintContext<'_>, pos: u32) -> Option<&'a Comment> {
    let comments = ctx.comments();
    let idx = comments.partition_point(|c| c.span.end <= pos);
    if idx == 0 {
        return None;
    }
    let comment = &comments[idx - 1];
    let gap = ctx.source_range(Span::new(comment.span.end, pos));
    gap.trim().is_empty().then_some(comment)
}

fn is_jsdoc_comment(comment: &Comment, ctx: &LintContext<'_>) -> bool {
    if !comment.is_block() {
        return false;
    }
    let content = ctx.source_range(comment.content_span());
    content.starts_with('*') && !content.starts_with("**")
}

fn is_non_jsdoc_block_comment(comment: &Comment, ctx: &LintContext<'_>) -> bool {
    comment.is_block() && !is_jsdoc_comment(comment, ctx)
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        ("export default defineComponent({ props: { /** doc */ foo: String } })", None),
        (
            "export default defineComponent({ props: { // line\n foo: String } })",
            Some(serde_json::json!([{ "type": "line" }])),
        ),
        (
            "export default defineComponent({ props: { /* block */ foo: String } })",
            Some(serde_json::json!([{ "type": "block" }])),
        ),
    ];
    let fail = vec![
        ("export default defineComponent({ props: { foo: String } })", None),
        ("export default defineComponent({ props: { /* not jsdoc */ foo: String } })", None),
        (
            "export default defineComponent({ props: { /** jsdoc */ foo: String } })",
            Some(serde_json::json!([{ "type": "block" }])),
        ),
    ];

    Tester::new(RequirePropComment::NAME, RequirePropComment::PLUGIN, pass, fail).test();
}
