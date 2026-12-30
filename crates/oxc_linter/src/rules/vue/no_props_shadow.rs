use oxc_ast::{
    AstKind,
    ast::{ArrayExpressionElement, Expression, ObjectPropertyKind, TSSignature},
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_semantic::{NodeId, SymbolFlags};
use oxc_span::Span;
use rustc_hash::FxHashSet;

use crate::{
    context::LintContext, frameworks::FrameworkOptions, rule::Rule,
    utils::for_each_define_props_type_signature,
};

fn no_props_shadow_diagnostic(name: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Declaration of '{name}' shadows the prop with the same name."))
        .with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct NoPropsShadow;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow top-level declarations in `<script setup>` that shadow prop names declared by `defineProps()`.
    ///
    /// ### Why is this bad?
    ///
    /// Shadowing a prop name in `<script setup>` hides the prop in `<template>` bindings and causes subtle bugs.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <script setup>
    /// defineProps(['foo'])
    /// const foo = 1
    /// </script>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <script setup>
    /// const { foo } = defineProps(['foo'])
    /// </script>
    /// ```
    NoPropsShadow,
    vue,
    correctness,
    version = "next",
    short_description = "Disallow declarations that shadow props in `<script setup>`.",
);

impl Rule for NoPropsShadow {
    fn run_once(&self, ctx: &LintContext<'_>) {
        let mut prop_names: FxHashSet<String> = FxHashSet::default();
        let mut props_declarators: FxHashSet<NodeId> = FxHashSet::default();

        if ctx.frameworks_options() == FrameworkOptions::VueSetup {
            collect_define_props_from_nodes(
                ctx.nodes(),
                Some(ctx),
                &mut prop_names,
                Some(&mut props_declarators),
            );
        } else if ctx.file_extension().is_some_and(|ext| ext == "vue") {
            // Normal `<script>` block alongside a `<script setup>` block: check this block's
            // top-level bindings against the sibling `<script setup>` block's `defineProps`.
            for host in ctx.other_file_hosts() {
                if host.framework_options() == FrameworkOptions::VueSetup {
                    collect_define_props_from_nodes(
                        host.semantic().nodes(),
                        None,
                        &mut prop_names,
                        None,
                    );
                }
            }
        } else {
            return;
        }

        if prop_names.is_empty() {
            return;
        }

        let scoping = ctx.scoping();
        let root_scope = scoping.root_scope_id();
        for (name, &symbol_id) in scoping.get_bindings(root_scope) {
            if !prop_names.contains(name.as_str()) {
                continue;
            }
            let flags = scoping.symbol_flags(symbol_id);
            // Skip type-only bindings (`type foo = ...`, `interface foo {}`, `import type { foo }`).
            if flags.is_type() && !flags.is_value() && !flags.intersects(SymbolFlags::Import) {
                continue;
            }
            let decl_node_id = scoping.symbol_declaration(symbol_id);
            if props_declarators.contains(&decl_node_id) {
                continue;
            }
            if is_type_only_import(decl_node_id, ctx) {
                continue;
            }
            let span = scoping.symbol_span(symbol_id);
            ctx.diagnostic(no_props_shadow_diagnostic(name.as_str(), span));
        }
    }
}

fn collect_define_props_from_nodes<'a>(
    nodes: &oxc_semantic::AstNodes<'a>,
    ctx_for_types: Option<&LintContext<'a>>,
    prop_names: &mut FxHashSet<String>,
    mut props_declarators: Option<&mut FxHashSet<NodeId>>,
) {
    for node in nodes {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        if !call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineProps") {
            continue;
        }

        if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression()) {
            collect_runtime_prop_names(arg.get_inner_expression(), prop_names);
        } else if let Some(type_args) = &call.type_arguments
            && let Some(first_type) = type_args.params.first()
        {
            if let Some(ctx) = ctx_for_types {
                for_each_define_props_type_signature(first_type, ctx, &mut |sig| {
                    if let TSSignature::TSPropertySignature(prop_sig) = sig
                        && let Some(name) =
                            prop_sig.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        prop_names.insert(name);
                    }
                });
            } else if let oxc_ast::ast::TSType::TSTypeLiteral(lit) = first_type {
                for member in &lit.members {
                    if let TSSignature::TSPropertySignature(prop_sig) = member
                        && let Some(name) =
                            prop_sig.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        prop_names.insert(name);
                    }
                }
            }
        }

        if let Some(decls) = props_declarators.as_deref_mut() {
            let parent = nodes.parent_node(node.id());
            let target = if let AstKind::CallExpression(parent_call) = parent.kind()
                && parent_call
                    .callee
                    .get_identifier_reference()
                    .is_some_and(|id| id.name == "withDefaults")
            {
                nodes.parent_node(parent.id())
            } else {
                parent
            };
            if matches!(target.kind(), AstKind::VariableDeclarator(_)) {
                decls.insert(target.id());
            }
        }
    }
}

fn is_type_only_import(decl_node_id: NodeId, ctx: &LintContext<'_>) -> bool {
    let decl_node = ctx.nodes().get_node(decl_node_id);
    match decl_node.kind() {
        AstKind::ImportSpecifier(spec) => {
            if spec.import_kind.is_type() {
                return true;
            }
            let parent = ctx.nodes().parent_node(decl_node_id);
            matches!(parent.kind(), AstKind::ImportDeclaration(d) if d.import_kind.is_type())
        }
        AstKind::ImportDefaultSpecifier(_) | AstKind::ImportNamespaceSpecifier(_) => {
            let parent = ctx.nodes().parent_node(decl_node_id);
            matches!(parent.kind(), AstKind::ImportDeclaration(d) if d.import_kind.is_type())
        }
        _ => false,
    }
}

fn collect_runtime_prop_names(expr: &Expression<'_>, out: &mut FxHashSet<String>) {
    match expr {
        Expression::ArrayExpression(arr) => {
            for elem in &arr.elements {
                if matches!(elem, ArrayExpressionElement::SpreadElement(_)) {
                    continue;
                }
                let Some(item) = elem.as_expression() else {
                    continue;
                };
                match item.get_inner_expression() {
                    Expression::StringLiteral(lit) => {
                        if let Some(s) = lit.value.as_str() {
                            out.insert(s.to_owned());
                        }
                    }
                    Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
                        if let Some(s) = tpl.single_quasi().and_then(oxc_str::JSStr::as_str) {
                            out.insert(s.to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
        Expression::ObjectExpression(obj) => {
            for prop_kind in &obj.properties {
                let key = match prop_kind {
                    ObjectPropertyKind::ObjectProperty(prop) => &prop.key,
                    ObjectPropertyKind::MethodProperty(method) => &method.key,
                    ObjectPropertyKind::SpreadProperty(_) => continue,
                };
                if let Some(name) = key.static_name().and_then(|n| n.as_str().map(str::to_owned)) {
                    out.insert(name);
                }
            }
        }
        _ => {}
    }
}

#[test]
fn test() {
    use std::path::PathBuf;

    use crate::tester::Tester;

    let pass = vec![
        (
            "<script setup>const { foo } = defineProps(['foo'])</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
        (
            "<script setup lang=\"ts\">defineProps<{ foo: string }>(); type foo = string</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];
    let fail = vec![(
        "<script setup>defineProps(['foo']); const foo = 1</script>",
        None,
        None,
        Some(PathBuf::from("A.vue")),
    )];

    Tester::new(NoPropsShadow::NAME, NoPropsShadow::PLUGIN, pass, fail).test();
}
