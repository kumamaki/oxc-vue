use oxc_ast::{
    AstKind,
    ast::{CallExpression, Expression},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::Span;

use crate::{
    AstNode, ast_util::get_declaration_from_reference_id, context::LintContext, rule::Rule,
    utils::is_vue_component_options_object_excluding_instance,
};

fn one_component_per_file_diagnostic(span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn("There is more than one component in this file.").with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct OneComponentPerFile;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Enforce that each Vue component is defined in its own file.
    ///
    /// ### Why is this bad?
    ///
    /// Defining multiple components in one file reduces reusability and makes navigation harder.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// Vue.component('comp-a', {})
    /// Vue.component('comp-b', {})
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({})
    /// ```
    OneComponentPerFile,
    vue,
    style,
    version = "next",
    short_description = "Enforce that each component should be in its own file.",
);

impl Rule for OneComponentPerFile {
    fn run_once(&self, ctx: &LintContext<'_>) {
        let mut components = Vec::new();
        for node in ctx.nodes() {
            let AstKind::ObjectExpression(obj) = node.kind() else {
                continue;
            };
            if !is_vue_component_options_object_excluding_instance(node, ctx) {
                continue;
            }
            if is_mixin_definition(node, ctx) || is_non_vue_call_definition(node, ctx) {
                continue;
            }
            components.push(obj.span);
        }

        if components.len() > 1 {
            for span in components {
                ctx.diagnostic(one_component_per_file_diagnostic(span));
            }
        }
    }
}

fn is_mixin_definition(node: &AstNode<'_>, ctx: &LintContext<'_>) -> bool {
    let parent = ctx.nodes().parent_node(node.id());
    let AstKind::CallExpression(call) = parent.kind() else {
        return false;
    };
    call.callee
        .get_member_expr()
        .and_then(oxc_ast::ast::MemberExpression::static_property_name)
        .is_some_and(|name| name.as_str() == Some("mixin"))
}

fn is_non_vue_call_definition(node: &AstNode<'_>, ctx: &LintContext<'_>) -> bool {
    let parent = ctx.nodes().parent_node(node.id());
    let AstKind::CallExpression(call) = parent.kind() else {
        return false;
    };
    let Some(ident) = call.callee.get_identifier_reference() else {
        return false;
    };
    let Some(decl_node) = get_declaration_from_reference_id(ident.reference_id(), ctx) else {
        // Unresolved global / auto-imported Vue helper (e.g. Nuxt `defineComponent`).
        return false;
    };
    !is_vue_source_declaration(decl_node, ctx)
}

fn is_vue_source_declaration(decl_node: &AstNode<'_>, ctx: &LintContext<'_>) -> bool {
    match decl_node.kind() {
        AstKind::ImportSpecifier(_)
        | AstKind::ImportDefaultSpecifier(_)
        | AstKind::ImportNamespaceSpecifier(_) => {
            let parent = ctx.nodes().parent_node(decl_node.id());
            let AstKind::ImportDeclaration(import_decl) = parent.kind() else {
                return false;
            };
            import_decl.source.value.as_str().is_some_and(is_vue_module_specifier)
        }
        AstKind::VariableDeclarator(decl) => {
            let Some(init) = decl.init.as_ref().map(Expression::get_inner_expression) else {
                return false;
            };
            is_vue_initializer(init)
        }
        _ => false,
    }
}

fn is_vue_initializer(expr: &Expression<'_>) -> bool {
    match expr.get_inner_expression() {
        Expression::Identifier(id) => id.name == "Vue",
        Expression::CallExpression(call) => {
            is_vue_require_call(call)
                || call.callee.get_identifier_reference().is_some_and(|id| id.name == "createApp")
        }
        other => other.get_member_expr().is_some_and(|member| is_vue_initializer(member.object())),
    }
}

fn is_vue_require_call(call: &CallExpression<'_>) -> bool {
    if !call.callee.get_identifier_reference().is_some_and(|id| id.name == "require") {
        return false;
    }
    let Some(first) = call.arguments.first().and_then(|arg| arg.as_expression()) else {
        return false;
    };
    match first.get_inner_expression() {
        Expression::StringLiteral(lit) => lit.value.as_str().is_some_and(is_vue_module_specifier),
        _ => false,
    }
}

fn is_vue_module_specifier(specifier: &str) -> bool {
    specifier == "vue"
        || specifier.starts_with("@vue/")
        || specifier == "nuxt"
        || specifier.starts_with("@nuxt/")
        || specifier == "#imports"
        || specifier == "#app"
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        "export default defineComponent({ name: 'A' })",
        "Vue.mixin({}); Vue.component('a', {});",
        "import { createApp } from 'other.js'; createApp({}); createApp({});",
        "function createApp() {} createApp({}); createApp({});",
        "const { createApp } = require('other.js'); createApp({}); createApp({});",
    ];

    let fail = vec!["Vue.component('a', {}); Vue.component('b', {});"];

    Tester::new(OneComponentPerFile::NAME, OneComponentPerFile::PLUGIN, pass, fail).test();
}
