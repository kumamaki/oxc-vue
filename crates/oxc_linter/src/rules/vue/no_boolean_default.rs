use oxc_ast::{
    AstKind,
    ast::{
        ArrayExpressionElement, BindingPattern, CallExpression, Expression, ObjectExpression,
        ObjectPropertyKind, TSSignature, TSType, VariableDeclarator,
    },
};
use oxc_diagnostics::OxcDiagnostic;
use oxc_macros::declare_oxc_lint;
use oxc_span::{GetSpan, Span};
use rustc_hash::FxHashMap;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    AstNode,
    ast_util::get_declaration_from_reference_id,
    context::LintContext,
    frameworks::FrameworkOptions,
    rule::{DefaultRuleConfig, Rule},
    utils::{
        for_each_define_props_type_signature, is_vue_component_options_object_excluding_instance,
    },
};

fn no_boolean_default_diagnostic(span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn("Boolean prop should not set a default (Vue defaults it to false).")
        .with_label(span)
}

fn default_false_diagnostic(span: Span) -> OxcDiagnostic {
    OxcDiagnostic::warn("Boolean prop should only be defaulted to false.").with_label(span)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
enum NoBooleanDefaultOption {
    /// Disallow setting any default on boolean props.
    #[default]
    #[serde(rename = "no-default")]
    NoDefault,
    /// Allow only `false` as a default on boolean props.
    #[serde(rename = "default-false")]
    DefaultFalse,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct NoBooleanDefault(NoBooleanDefaultOption);

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow boolean props from setting a default value (or require the default to be `false`).
    ///
    /// ### Why is this bad?
    ///
    /// Vue automatically defaults omitted boolean props to `false`, matching HTML boolean attribute semantics.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     disabled: {
    ///       type: Boolean,
    ///       default: true,
    ///     },
    ///   },
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```js
    /// export default defineComponent({
    ///   props: {
    ///     disabled: Boolean,
    ///   },
    /// })
    /// ```
    NoBooleanDefault,
    vue,
    restriction,
    config = NoBooleanDefaultOption,
    version = "next",
    short_description = "Disallow boolean defaults.",
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum BooleanPropKind {
    Single,
    Multiple,
}

impl Rule for NoBooleanDefault {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        DefaultRuleConfig::<Self>::from_value(value).map(DefaultRuleConfig::into_inner)
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        match node.kind() {
            AstKind::ObjectExpression(obj) => {
                if !is_vue_component_options_object_excluding_instance(node, ctx) {
                    return;
                }
                let Some(props_obj) = find_object_property_object(obj, "props") else {
                    return;
                };
                self.check_object_props(props_obj, &FxHashMap::default(), ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && is_define_props_call(call) =>
            {
                let external_defaults = collect_script_setup_prop_defaults(node, ctx);
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression())
                    && let Expression::ObjectExpression(props_obj) = arg.get_inner_expression()
                {
                    self.check_object_props(props_obj, &external_defaults, ctx);
                } else if let Some(type_args) = &call.type_arguments
                    && let Some(first_type) = type_args.params.first()
                {
                    self.check_type_props(first_type, &external_defaults, ctx);
                }
            }
            _ => {}
        }
    }
}

impl NoBooleanDefault {
    fn check_object_props<'a>(
        &self,
        props_obj: &ObjectExpression<'a>,
        external_defaults: &FxHashMap<String, Vec<DefaultValue<'a>>>,
        ctx: &LintContext<'a>,
    ) {
        for prop_kind in &props_obj.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
                continue;
            };
            let prop_val = prop.value.get_inner_expression();
            let Some(kind) = boolean_prop_kind_from_value(prop_val) else {
                continue;
            };
            let is_multiple = kind == BooleanPropKind::Multiple;

            if let Expression::ObjectExpression(def_obj) = prop_val
                && let Some(default_val) = find_default_value(def_obj)
            {
                self.verify_default_value(default_val, is_multiple, ctx);
            }

            if let Some(prop_name) =
                prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                && let Some(defaults) = external_defaults.get(&prop_name)
            {
                for &default_val in defaults {
                    self.verify_default_value(default_val, is_multiple, ctx);
                }
            }
        }
    }

    fn check_type_props<'a>(
        &self,
        ts_type: &TSType<'a>,
        external_defaults: &FxHashMap<String, Vec<DefaultValue<'a>>>,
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
            let Some(type_ann) = &prop_sig.type_annotation else {
                return;
            };
            let Some(kind) = boolean_prop_kind_from_ts_type(&type_ann.type_annotation) else {
                return;
            };
            let is_multiple = kind == BooleanPropKind::Multiple;
            if let Some(defaults) = external_defaults.get(&prop_name) {
                for &default_val in defaults {
                    self.verify_default_value(default_val, is_multiple, ctx);
                }
            }
        });
    }

    fn verify_default_value(
        &self,
        default_val: DefaultValue<'_>,
        is_multiple: bool,
        ctx: &LintContext<'_>,
    ) {
        let (span, bool_lit) = match default_val {
            DefaultValue::Expr(expr) => {
                let bool_lit = match expr {
                    Expression::BooleanLiteral(lit) => Some(lit.value),
                    _ => None,
                };
                (expr.span(), bool_lit)
            }
            DefaultValue::Method(span) => (span, None),
        };
        if is_multiple && bool_lit.is_none() {
            return;
        }
        match self.0 {
            NoBooleanDefaultOption::NoDefault => {
                ctx.diagnostic(no_boolean_default_diagnostic(span));
            }
            NoBooleanDefaultOption::DefaultFalse => {
                if bool_lit != Some(false) {
                    ctx.diagnostic(default_false_diagnostic(span));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum DefaultValue<'a> {
    Expr(&'a Expression<'a>),
    Method(Span),
}

fn find_default_value<'a>(obj: &'a ObjectExpression<'a>) -> Option<DefaultValue<'a>> {
    obj.properties.iter().find_map(|prop_kind| match prop_kind {
        ObjectPropertyKind::ObjectProperty(prop) => {
            prop.key.is_specific_static_name("default").then_some(DefaultValue::Expr(&prop.value))
        }
        ObjectPropertyKind::MethodProperty(method) => method
            .key
            .is_specific_static_name("default")
            .then_some(DefaultValue::Method(method.value.span)),
        ObjectPropertyKind::SpreadProperty(_) => None,
    })
}

fn is_define_props_call(call: &CallExpression<'_>) -> bool {
    call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineProps")
}

fn boolean_prop_kind_from_value(expr: &Expression<'_>) -> Option<BooleanPropKind> {
    if let Some(kind) = boolean_type_expr(expr) {
        return Some(kind);
    }
    let Expression::ObjectExpression(obj) = expr else {
        return None;
    };
    let type_val = find_property_value(obj, "type")?.get_inner_expression();
    boolean_type_expr(type_val)
}

fn boolean_type_expr(expr: &Expression<'_>) -> Option<BooleanPropKind> {
    match expr.get_inner_expression() {
        Expression::Identifier(id) if id.name == "Boolean" => Some(BooleanPropKind::Single),
        Expression::ArrayExpression(arr) => {
            let mut non_elision = 0usize;
            let mut has_boolean = false;
            for elem in &arr.elements {
                match elem {
                    ArrayExpressionElement::Elision(_) => {}
                    ArrayExpressionElement::SpreadElement(_) => {
                        non_elision += 1;
                    }
                    other => {
                        non_elision += 1;
                        if let Some(expr) = other.as_expression()
                            && let Expression::Identifier(id) = expr.get_inner_expression()
                            && id.name == "Boolean"
                        {
                            has_boolean = true;
                        }
                    }
                }
            }
            if has_boolean {
                Some(if non_elision == 1 {
                    BooleanPropKind::Single
                } else {
                    BooleanPropKind::Multiple
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn boolean_prop_kind_from_ts_type(ts_type: &TSType<'_>) -> Option<BooleanPropKind> {
    let mut has_boolean = false;
    let mut has_other = false;
    collect_ts_type_kinds(ts_type, &mut has_boolean, &mut has_other);
    if has_boolean {
        Some(if has_other { BooleanPropKind::Multiple } else { BooleanPropKind::Single })
    } else {
        None
    }
}

fn collect_ts_type_kinds(ts_type: &TSType<'_>, has_boolean: &mut bool, has_other: &mut bool) {
    match ts_type {
        TSType::TSBooleanKeyword(_) => *has_boolean = true,
        TSType::TSLiteralType(lit)
            if matches!(lit.literal, oxc_ast::ast::TSLiteral::BooleanLiteral(_)) =>
        {
            *has_boolean = true;
        }
        TSType::TSParenthesizedType(paren) => {
            collect_ts_type_kinds(&paren.type_annotation, has_boolean, has_other);
        }
        TSType::TSUnionType(union) => {
            for member in &union.types {
                collect_ts_type_kinds(member, has_boolean, has_other);
            }
        }
        TSType::TSUndefinedKeyword(_) | TSType::TSNullKeyword(_) => {}
        _ => *has_other = true,
    }
}

fn collect_script_setup_prop_defaults<'a>(
    define_props_node: &AstNode<'a>,
    ctx: &LintContext<'a>,
) -> FxHashMap<String, Vec<DefaultValue<'a>>> {
    let mut defaults: FxHashMap<String, Vec<DefaultValue<'a>>> = FxHashMap::default();
    let parent = ctx.nodes().parent_node(define_props_node.id());

    // Case 1: `withDefaults(defineProps<...>(), { prop: value })` or `withDefaults(..., defaults)`
    if let AstKind::CallExpression(with_defaults_call) = parent.kind()
        && with_defaults_call
            .callee
            .get_identifier_reference()
            .is_some_and(|id| id.name == "withDefaults")
        && let Some(arg) = with_defaults_call.arguments.get(1).and_then(|a| a.as_expression())
        && let Some(defaults_obj) = resolve_object_expression(arg, ctx)
    {
        for prop_kind in &defaults_obj.properties {
            match prop_kind {
                ObjectPropertyKind::ObjectProperty(prop) => {
                    if let Some(name) =
                        prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        defaults.entry(name).or_default().push(DefaultValue::Expr(&prop.value));
                    }
                }
                ObjectPropertyKind::MethodProperty(method) => {
                    if let Some(name) =
                        method.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    {
                        defaults
                            .entry(name)
                            .or_default()
                            .push(DefaultValue::Method(method.value.span));
                    }
                }
                ObjectPropertyKind::SpreadProperty(_) => {}
            }
        }
        let grand_parent = ctx.nodes().parent_node(parent.id());
        if let AstKind::VariableDeclarator(decl) = grand_parent.kind() {
            collect_destructured_defaults(decl, &mut defaults);
        }
        return defaults;
    }

    // Case 2: Reactive props destructure `const { foo = true } = defineProps<...>()`
    if let AstKind::VariableDeclarator(decl) = parent.kind() {
        collect_destructured_defaults(decl, &mut defaults);
    }

    defaults
}

fn collect_destructured_defaults<'a>(
    decl: &'a VariableDeclarator<'a>,
    defaults: &mut FxHashMap<String, Vec<DefaultValue<'a>>>,
) {
    let BindingPattern::ObjectPattern(obj_pat) = &decl.id else {
        return;
    };
    for prop in &obj_pat.properties {
        if let BindingPattern::AssignmentPattern(assign) = &prop.value
            && let Some(name) = prop.key.static_name().and_then(|n| n.as_str().map(str::to_owned))
        {
            defaults.entry(name).or_default().push(DefaultValue::Expr(&assign.right));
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
            let init = decl.init.as_ref()?.get_inner_expression();
            match init {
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
    match find_property_value(obj, name)?.get_inner_expression() {
        Expression::ObjectExpression(inner) => Some(inner),
        _ => None,
    }
}

fn find_property_value<'a>(
    obj: &'a ObjectExpression<'a>,
    name: &str,
) -> Option<&'a Expression<'a>> {
    obj.properties.iter().find_map(|prop_kind| {
        let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
            return None;
        };
        prop.key.is_specific_static_name(name).then_some(&prop.value)
    })
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        ("export default defineComponent({ props: { foo: Boolean } })", None),
        (
            "export default defineComponent({ props: { foo: { type: Boolean, default: false } } })",
            Some(serde_json::json!(["default-false"])),
        ),
        (
            "export default defineComponent({ props: { foo: { type: [Boolean, String], default: 'abc' } } })",
            None,
        ),
    ];

    let fail = vec![
        (
            "export default defineComponent({ props: { foo: { type: Boolean, default: false } } })",
            None,
        ),
        (
            "export default defineComponent({ props: { foo: { type: Boolean, default: true } } })",
            Some(serde_json::json!(["default-false"])),
        ),
        (
            "export default defineComponent({ props: { foo: { type: [Boolean, String], default: true } } })",
            None,
        ),
    ];

    Tester::new(NoBooleanDefault::NAME, NoBooleanDefault::PLUGIN, pass, fail).test();
}
