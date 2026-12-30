use oxc_ast::{
    AstKind,
    ast::{
        ArrayExpressionElement, ArrowFunctionBody, ArrowFunctionExpression, BindingPattern,
        CallExpression, Expression, Function, FunctionBody, ObjectExpression, ObjectPropertyKind,
        ReturnStatement, TSLiteral, TSSignature, TSType, TSTypeName, VariableDeclarator,
    },
};
use oxc_ast_visit::Visit;
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};
use rustc_hash::FxHashMap;

use crate::{
    AstNode,
    ast_util::get_declaration_from_reference_id,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::Rule,
    utils::{for_each_define_props_type_signature, is_vue_component_options_object},
};

fn invalid_default_type_diagnostic(name: &str, types: &str, span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn(format!("Type of the default value for '{name}' prop must be a {types}."))
        .with_label(span)
}

#[derive(Debug, Default, Clone)]
pub struct RequireValidDefaultProp;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Enforce that prop default values match their declared prop types.
    ///
    /// ### Why is this bad?
    ///
    /// Returning a mismatched default value (or using a bare object/array literal instead of a factory function) causes Vue runtime warnings or shared mutable state across component instances.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     items: {
    ///       type: Array,
    ///       default: [],
    ///     },
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     items: {
    ///       type: Array,
    ///       default: () => [],
    ///     },
    ///   },
    /// })
    /// ```
    RequireValidDefaultProp,
    vue,
    correctness,
    version = "next",
    short_description = "Enforce props default values to be valid.",
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum DefaultSource {
    DefaultProperty,
    WithDefaults,
    Assignment,
}

#[derive(Clone, Copy)]
enum DefaultExpr<'a> {
    Expr(&'a Expression<'a>),
    Method(&'a Function<'a>),
}

#[derive(Clone, Copy)]
struct DefaultDef<'a> {
    src: DefaultSource,
    expr: DefaultExpr<'a>,
}

enum ValueKind<'a> {
    Primitive(&'static str),
    FunctionArrowExpr(Span, Option<&'static str>),
    FunctionBlock(&'a FunctionBody<'a>),
}

impl Rule for RequireValidDefaultProp {
    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if !is_vue_component_options_object(node, ctx) {
                    return;
                }
                let Some(props_obj) = find_object_property_object(obj, "props") else {
                    return;
                };
                check_object_props(props_obj, &FxHashMap::default(), ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup =>
            {
                let Some(callee_name) =
                    call.callee.get_identifier_reference().map(|id| id.name.as_str())
                else {
                    return;
                };
                match callee_name {
                    "defineProps" => {
                        let external_defaults = collect_script_setup_defaults(node, ctx);
                        if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression())
                            && let Expression::ObjectExpression(props_obj) =
                                arg.get_inner_expression()
                        {
                            check_object_props(props_obj, &external_defaults, ctx);
                        } else if let Some(type_args) = &call.type_arguments
                            && let Some(first_type) = type_args.params.first()
                        {
                            check_type_props(first_type, &external_defaults, ctx);
                        }
                    }
                    "defineModel" => check_define_model(call, ctx),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn check_object_props<'a>(
    props_obj: &'a ObjectExpression<'a>,
    external_defaults: &FxHashMap<String, Vec<DefaultDef<'a>>>,
    ctx: &LintContext<'a>,
) {
    for prop_kind in &props_obj.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
            continue;
        };
        let prop_name = prop
            .key
            .static_name()
            .and_then(|n| n.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("[{}]", ctx.source_range(prop.key.span())));

        let mut type_names: Vec<&'static str> = Vec::new();
        let mut defaults: Vec<DefaultDef<'a>> = Vec::new();

        match prop.value.get_inner_expression() {
            Expression::ObjectExpression(def_obj) => {
                let Some(type_expr) = find_uncomputed_ident_property_value(def_obj, "type") else {
                    continue;
                };
                collect_runtime_native_types(type_expr, &mut type_names);
                if let Some(def) = find_uncomputed_default(def_obj) {
                    defaults.push(DefaultDef { src: DefaultSource::DefaultProperty, expr: def });
                }
            }
            other => {
                collect_runtime_native_types(other, &mut type_names);
            }
        }

        if let Some(static_name) = prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
            && let Some(extra) = external_defaults.get(&static_name)
        {
            defaults.extend(extra.iter().copied());
        }

        if type_names.is_empty() || defaults.is_empty() {
            continue;
        }
        for def in defaults {
            verify_default(&prop_name, &type_names, def, ctx);
        }
    }
}

fn check_type_props<'a>(
    ts_type: &TSType<'a>,
    external_defaults: &FxHashMap<String, Vec<DefaultDef<'a>>>,
    ctx: &LintContext<'a>,
) {
    for_each_define_props_type_signature(ts_type, ctx, &mut |sig| {
        let TSSignature::TSPropertySignature(prop_sig) = sig else {
            return;
        };
        let Some(prop_name) =
            prop_sig.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
        else {
            return;
        };
        let Some(defaults) = external_defaults.get(&prop_name) else {
            return;
        };
        let Some(type_ann) = &prop_sig.type_annotation else {
            return;
        };
        let mut type_names = Vec::new();
        infer_runtime_types_from_ts(&type_ann.type_annotation, ctx, &mut type_names);
        if type_names.is_empty() {
            return;
        }
        for &def in defaults {
            verify_default(&prop_name, &type_names, def, ctx);
        }
    });
}

fn check_define_model<'a>(call: &'a CallExpression<'a>, ctx: &LintContext<'a>) {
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
    let Some(def) = find_uncomputed_default(options_obj) else {
        return;
    };

    let mut type_names = Vec::new();
    if let Some(type_args) = &call.type_arguments
        && let Some(first_type) = type_args.params.first()
    {
        infer_runtime_types_from_ts(first_type, ctx, &mut type_names);
    } else if let Some(type_expr) = find_uncomputed_ident_property_value(options_obj, "type") {
        collect_runtime_native_types(type_expr, &mut type_names);
    }

    if type_names.is_empty() {
        return;
    }
    verify_default(
        &model_name,
        &type_names,
        DefaultDef { src: DefaultSource::DefaultProperty, expr: def },
        ctx,
    );
}

fn verify_default(
    prop_name: &str,
    type_names: &[&'static str],
    def: DefaultDef<'_>,
    ctx: &LintContext<'_>,
) {
    let (expr_span, value_kind) = match def.expr {
        DefaultExpr::Expr(expr) => {
            let Some((inner_span, kind)) = get_value_kind(expr) else {
                return;
            };
            (inner_span, kind)
        }
        DefaultExpr::Method(func) => {
            let Some(body) = &func.body else {
                return;
            };
            (func.span, ValueKind::FunctionBlock(body))
        }
    };

    match value_kind {
        ValueKind::FunctionArrowExpr(body_span, return_type) => {
            if type_names.contains(&"Function") {
                return;
            }
            if def.src == DefaultSource::Assignment {
                report_invalid(prop_name, type_names, expr_span, false, ctx);
                return;
            }
            if let Some(ret_ty) = return_type
                && !type_names.contains(&ret_ty)
            {
                report_invalid(prop_name, type_names, body_span, false, ctx);
            }
        }
        ValueKind::FunctionBlock(body) => {
            if type_names.contains(&"Function") {
                return;
            }
            if def.src == DefaultSource::Assignment {
                report_invalid(prop_name, type_names, expr_span, false, ctx);
                return;
            }
            let mut returns = Vec::new();
            let mut collector = DirectReturnCollector { returns: &mut returns };
            collector.visit_function_body(body);
            for (ret_span, ret_ty) in returns {
                if !type_names.contains(&ret_ty) {
                    report_invalid(prop_name, type_names, ret_span, false, ctx);
                }
            }
        }
        ValueKind::Primitive(actual_ty) => {
            if type_names.contains(&actual_ty)
                && (def.src == DefaultSource::Assignment || !is_function_value_type(actual_ty))
            {
                return;
            }
            report_invalid(
                prop_name,
                type_names,
                expr_span,
                def.src != DefaultSource::Assignment,
                ctx,
            );
        }
    }
}

fn report_invalid(
    prop_name: &str,
    type_names: &[&'static str],
    span: Span,
    map_object_types_to_function: bool,
    ctx: &LintContext<'_>,
) {
    let formatted: Vec<&'static str> = if map_object_types_to_function {
        let mut out = Vec::with_capacity(type_names.len());
        for &ty in type_names {
            let mapped = if is_function_value_type(ty) { "function" } else { lower_type(ty) };
            if !out.contains(&mapped) {
                out.push(mapped);
            }
        }
        out
    } else {
        type_names.iter().map(|&ty| lower_type(ty)).collect()
    };
    ctx.diagnostic(invalid_default_type_diagnostic(prop_name, &formatted.join(" or "), span));
}

fn lower_type(ty: &'static str) -> &'static str {
    match ty {
        "String" => "string",
        "Number" => "number",
        "Boolean" => "boolean",
        "Function" => "function",
        "Object" => "object",
        "Array" => "array",
        "Symbol" => "symbol",
        "BigInt" => "bigint",
        other => other,
    }
}

fn is_native_type(name: &str) -> Option<&'static str> {
    match name {
        "String" => Some("String"),
        "Number" => Some("Number"),
        "Boolean" => Some("Boolean"),
        "Function" => Some("Function"),
        "Object" => Some("Object"),
        "Array" => Some("Array"),
        "Symbol" => Some("Symbol"),
        "BigInt" => Some("BigInt"),
        _ => None,
    }
}

fn is_function_value_type(ty: &str) -> bool {
    matches!(ty, "Function" | "Object" | "Array")
}

fn push_unique(out: &mut Vec<&'static str>, ty: &'static str) {
    if !out.contains(&ty) {
        out.push(ty);
    }
}

fn collect_runtime_native_types(expr: &Expression<'_>, out: &mut Vec<&'static str>) {
    match expr.get_inner_expression() {
        Expression::Identifier(id) => {
            if let Some(ty) = is_native_type(id.name.as_str()) {
                push_unique(out, ty);
            }
        }
        Expression::ArrayExpression(arr) => {
            for elem in &arr.elements {
                if matches!(elem, ArrayExpressionElement::SpreadElement(_)) {
                    continue;
                }
                if let Some(item) = elem.as_expression()
                    && let Expression::Identifier(id) = item.get_inner_expression()
                    && let Some(ty) = is_native_type(id.name.as_str())
                {
                    push_unique(out, ty);
                }
            }
        }
        _ => {}
    }
}

fn infer_runtime_types_from_ts(
    ts_type: &TSType<'_>,
    ctx: &LintContext<'_>,
    out: &mut Vec<&'static str>,
) {
    infer_runtime_types_from_ts_depth(ts_type, ctx, out, 0);
}

fn infer_runtime_types_from_ts_depth(
    ts_type: &TSType<'_>,
    ctx: &LintContext<'_>,
    out: &mut Vec<&'static str>,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    match ts_type {
        TSType::TSStringKeyword(_) | TSType::TSTemplateLiteralType(_) => {
            push_unique(out, "String");
        }
        TSType::TSNumberKeyword(_) => push_unique(out, "Number"),
        TSType::TSBooleanKeyword(_) => push_unique(out, "Boolean"),
        TSType::TSBigIntKeyword(_) => push_unique(out, "BigInt"),
        TSType::TSSymbolKeyword(_) => push_unique(out, "Symbol"),
        TSType::TSObjectKeyword(_) | TSType::TSTypeLiteral(_) => push_unique(out, "Object"),
        TSType::TSArrayType(_) | TSType::TSTupleType(_) => push_unique(out, "Array"),
        TSType::TSFunctionType(_) | TSType::TSConstructorType(_) => push_unique(out, "Function"),
        TSType::TSLiteralType(lit) => match &lit.literal {
            TSLiteral::StringLiteral(_) | TSLiteral::TemplateLiteral(_) => {
                push_unique(out, "String");
            }
            TSLiteral::NumericLiteral(_) | TSLiteral::UnaryExpression(_) => {
                push_unique(out, "Number");
            }
            TSLiteral::BooleanLiteral(_) => push_unique(out, "Boolean"),
            TSLiteral::BigIntLiteral(_) => push_unique(out, "BigInt"),
        },
        TSType::TSParenthesizedType(paren) => {
            infer_runtime_types_from_ts_depth(&paren.type_annotation, ctx, out, depth + 1);
        }
        TSType::TSUnionType(union) => {
            for member in &union.types {
                infer_runtime_types_from_ts_depth(member, ctx, out, depth + 1);
            }
        }
        TSType::TSIntersectionType(_) => push_unique(out, "Object"),
        TSType::TSTypeReference(type_ref) => {
            if let TSTypeName::IdentifierReference(ident) = &type_ref.type_name {
                match ident.name.as_str() {
                    "Array" | "ReadonlyArray" => push_unique(out, "Array"),
                    "Record" | "Partial" | "Required" | "Readonly" | "Pick" | "Omit" | "Object" => {
                        push_unique(out, "Object");
                    }
                    "Function" => push_unique(out, "Function"),
                    "String" => push_unique(out, "String"),
                    "Number" => push_unique(out, "Number"),
                    "Boolean" => push_unique(out, "Boolean"),
                    "Symbol" => push_unique(out, "Symbol"),
                    "BigInt" => push_unique(out, "BigInt"),
                    _ => {
                        if let Some(decl_node) =
                            get_declaration_from_reference_id(ident.reference_id(), ctx)
                        {
                            match decl_node.kind() {
                                AstKind::TSTypeAliasDeclaration(alias) => {
                                    infer_runtime_types_from_ts_depth(
                                        &alias.type_annotation,
                                        ctx,
                                        out,
                                        depth + 1,
                                    );
                                }
                                AstKind::TSInterfaceDeclaration(_) => {
                                    push_unique(out, "Object");
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn get_value_kind<'a>(expr: &'a Expression<'a>) -> Option<(Span, ValueKind<'a>)> {
    let mut current = expr;
    loop {
        current = match current {
            Expression::ParenthesizedExpression(p) => &p.expression,
            Expression::ChainExpression(c) => match &c.expression {
                oxc_ast::ast::ChainElement::CallExpression(call) => {
                    return call
                        .callee
                        .get_identifier_reference()
                        .and_then(|id| is_native_type(id.name.as_str()))
                        .map(|ty| (call.span, ValueKind::Primitive(ty)));
                }
                _ => return None,
            },
            _ => break,
        };
    }

    let span = current.span();
    let kind = match current {
        Expression::CallExpression(call) => call
            .callee
            .get_identifier_reference()
            .and_then(|id| is_native_type(id.name.as_str()))
            .map(ValueKind::Primitive),
        Expression::TemplateLiteral(_) | Expression::StringLiteral(_) => {
            Some(ValueKind::Primitive("String"))
        }
        Expression::NumericLiteral(_) => Some(ValueKind::Primitive("Number")),
        Expression::BooleanLiteral(_) => Some(ValueKind::Primitive("Boolean")),
        Expression::BigIntLiteral(_) => Some(ValueKind::Primitive("BigInt")),
        Expression::ArrayExpression(_) => Some(ValueKind::Primitive("Array")),
        Expression::ObjectExpression(_) => Some(ValueKind::Primitive("Object")),
        Expression::FunctionExpression(func) => func.body.as_deref().map(ValueKind::FunctionBlock),
        Expression::ArrowFunctionExpression(arrow) => match &arrow.body {
            ArrowFunctionBody::FunctionBody(body) => Some(ValueKind::FunctionBlock(body)),
            other => {
                let expr = other.as_expression()?;
                let ret_ty = match get_value_kind(expr) {
                    Some((_, ValueKind::Primitive(ty))) => Some(ty),
                    Some((
                        _,
                        ValueKind::FunctionArrowExpr(_, _) | ValueKind::FunctionBlock(_),
                    )) => Some("Function"),
                    None => None,
                };
                Some(ValueKind::FunctionArrowExpr(expr.span(), ret_ty))
            }
        },
        _ => None,
    }?;
    Some((span, kind))
}

struct DirectReturnCollector<'out> {
    returns: &'out mut Vec<(Span, &'static str)>,
}

impl<'a> Visit<'a> for DirectReturnCollector<'_> {
    fn visit_return_statement(&mut self, stmt: &ReturnStatement<'a>) {
        if let Some(arg) = &stmt.argument
            && let Some((span, kind)) = get_value_kind(arg)
        {
            let ret_ty = match kind {
                ValueKind::Primitive(ty) => ty,
                ValueKind::FunctionArrowExpr(_, _) | ValueKind::FunctionBlock(_) => "Function",
            };
            self.returns.push((span, ret_ty));
        }
    }

    fn visit_function(&mut self, _func: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {
        // Do not descend into nested functions.
    }

    fn visit_arrow_function_expression(&mut self, _arrow: &ArrowFunctionExpression<'a>) {
        // Do not descend into nested arrow functions.
    }
}

fn collect_script_setup_defaults<'a>(
    define_props_node: &AstNode<'a>,
    ctx: &LintContext<'a>,
) -> FxHashMap<String, Vec<DefaultDef<'a>>> {
    let mut defaults: FxHashMap<String, Vec<DefaultDef<'a>>> = FxHashMap::default();
    let parent = ctx.nodes().parent_node(define_props_node.id());
    let mut var_parent = parent;

    if let AstKind::CallExpression(call) = parent.kind()
        && call.callee.get_identifier_reference().is_some_and(|id| id.name == "withDefaults")
        && let Some(arg) = call.arguments.get(1).and_then(|a| a.as_expression())
        && let Some(defaults_obj) = resolve_object_expression(arg, ctx)
    {
        for prop_kind in &defaults_obj.properties {
            match prop_kind {
                ObjectPropertyKind::ObjectProperty(prop) => {
                    if let Some(name) =
                        prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        defaults.entry(name).or_default().push(DefaultDef {
                            src: DefaultSource::WithDefaults,
                            expr: DefaultExpr::Expr(&prop.value),
                        });
                    }
                }
                ObjectPropertyKind::MethodProperty(method) => {
                    if let Some(name) =
                        method.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        defaults.entry(name).or_default().push(DefaultDef {
                            src: DefaultSource::WithDefaults,
                            expr: DefaultExpr::Method(&method.value),
                        });
                    }
                }
                ObjectPropertyKind::SpreadProperty(_) => {}
            }
        }
        var_parent = ctx.nodes().parent_node(parent.id());
    }

    if let AstKind::VariableDeclarator(decl) = var_parent.kind() {
        collect_destructured_defaults(decl, &mut defaults);
    }

    defaults
}

fn collect_destructured_defaults<'a>(
    decl: &'a VariableDeclarator<'a>,
    defaults: &mut FxHashMap<String, Vec<DefaultDef<'a>>>,
) {
    let BindingPattern::ObjectPattern(obj_pat) = &decl.id else {
        return;
    };
    for prop in &obj_pat.properties {
        if let BindingPattern::AssignmentPattern(assign) = &prop.value
            && let Some(name) = prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
        {
            defaults.entry(name).or_default().push(DefaultDef {
                src: DefaultSource::Assignment,
                expr: DefaultExpr::Expr(&assign.right),
            });
        }
    }
}

fn resolve_object_expression<'a>(
    expr: &'a Expression<'a>,
    ctx: &LintContext<'a>,
) -> Option<&'a ObjectExpression<'a>> {
    match expr.get_inner_expression() {
        Expression::ObjectExpression(obj) => Some(obj),
        Expression::Identifier(ident) => {
            let decl_node = get_declaration_from_reference_id(ident.reference_id(), ctx)?;
            let AstKind::VariableDeclarator(decl) = decl_node.kind() else {
                return None;
            };
            match decl.init.as_ref()?.get_inner_expression() {
                Expression::ObjectExpression(obj) => Some(obj),
                _ => None,
            }
        }
        _ => None,
    }
}

fn find_object_property_object<'a>(
    obj: &'a ObjectExpression<'a>,
    name: &str,
) -> Option<&'a ObjectExpression<'a>> {
    obj.properties.iter().find_map(|prop_kind| {
        let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
            return None;
        };
        if !prop.key.is_specific_static_name(name) {
            return None;
        }
        match prop.value.get_inner_expression() {
            Expression::ObjectExpression(inner) => Some(inner.as_ref()),
            _ => None,
        }
    })
}

fn find_uncomputed_ident_property_value<'a>(
    obj: &'a ObjectExpression<'a>,
    name: &str,
) -> Option<&'a Expression<'a>> {
    obj.properties.iter().find_map(|prop_kind| {
        let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
            return None;
        };
        if prop.key.is_expression() {
            return None;
        }
        match &prop.key {
            oxc_ast::ast::PropertyKey::StaticIdentifier(id) if id.name == name => Some(&prop.value),
            _ => None,
        }
    })
}

fn find_uncomputed_default<'a>(obj: &'a ObjectExpression<'a>) -> Option<DefaultExpr<'a>> {
    obj.properties.iter().find_map(|prop_kind| match prop_kind {
        ObjectPropertyKind::ObjectProperty(prop) => match &prop.key {
            oxc_ast::ast::PropertyKey::StaticIdentifier(id) if id.name == "default" => {
                Some(DefaultExpr::Expr(&prop.value))
            }
            _ => None,
        },
        ObjectPropertyKind::MethodProperty(method) => match &method.key {
            oxc_ast::ast::PropertyKey::StaticIdentifier(id) if id.name == "default" => {
                Some(DefaultExpr::Method(&method.value))
            }
            _ => None,
        },
        ObjectPropertyKind::SpreadProperty(_) => None,
    })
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
            "export default defineComponent({ props: { items: { type: Array, default: () => [] } } })",
            None,
            None,
            None,
        ),
        (
            "<script setup lang=\"ts\">const { items = [] } = defineProps<{ items?: string[] }>()</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];
    let fail = vec![
        (
            "export default defineComponent({ props: { items: { type: Array, default: [] } } })",
            None,
            None,
            None,
        ),
        (
            "export default defineComponent({ props: { name: { type: String, default: () => 123 } } })",
            None,
            None,
            None,
        ),
        (
            "<script setup lang=\"ts\">const { items = () => [] } = defineProps<{ items?: string[] }>()</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
        (
            "<script setup lang=\"ts\">defineModel<string>({ default: 123 })</script>",
            None,
            None,
            Some(PathBuf::from("A.vue")),
        ),
    ];

    Tester::new(RequireValidDefaultProp::NAME, RequireValidDefaultProp::PLUGIN, pass, fail).test();
}
