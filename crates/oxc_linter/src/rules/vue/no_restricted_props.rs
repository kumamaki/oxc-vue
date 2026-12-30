use lazy_regex::regex::{Regex, RegexBuilder};
use oxc_ast::{
    AstKind,
    ast::{
        ArrayExpressionElement, BindingPattern, Expression, ObjectExpression, ObjectPropertyKind,
        PropertyKey, TSSignature,
    },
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

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
enum RawRestrictedProp {
    Name(String),
    Object { name: String, message: Option<String>, suggest: Option<String> },
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
struct NoRestrictedPropsConfig(Vec<RawRestrictedProp>);

#[derive(Debug, Clone)]
enum PropMatcher {
    Exact(String),
    Regex(Regex),
}

impl PropMatcher {
    fn matches(&self, value: &str) -> bool {
        match self {
            Self::Exact(s) => s == value,
            Self::Regex(re) => re.is_match(value),
        }
    }
}

#[derive(Debug, Clone)]
struct RestrictedPropEntry {
    matcher: PropMatcher,
    message: Option<String>,
    suggest: Option<String>,
}

#[derive(Debug, Default, Clone)]
#[expect(clippy::box_collection)] // Thin pointer keeps `RuleEnum` <= 16 bytes.
pub struct NoRestrictedProps(Box<Vec<RestrictedPropEntry>>);

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Disallow specific prop names in Options API `props` and `<script setup>` `defineProps()`.
    ///
    /// ### Why is this bad?
    ///
    /// Prevents deprecated or forbidden prop names across components.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule with `["foo"]`:
    /// ```js
    /// export default defineComponent({
    ///   props: ['foo'],
    /// })
    /// ```
    ///
    /// Examples of **correct** code for this rule with `["foo"]`:
    /// ```js
    /// export default defineComponent({
    ///   props: ['bar'],
    /// })
    /// ```
    NoRestrictedProps,
    vue,
    restriction,
    suggestion,
    config = NoRestrictedPropsConfig,
    version = "next",
    short_description = "Disallow specific props.",
);

impl Rule for NoRestrictedProps {
    fn from_configuration(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let raw_items: Vec<RawRestrictedProp> = match value {
            serde_json::Value::Array(items) => {
                serde_json::from_value(serde_json::Value::Array(items))?
            }
            other => {
                DefaultRuleConfig::<NoRestrictedPropsConfig>::from_value(other)?.into_inner().0
            }
        };
        let mut entries = Vec::with_capacity(raw_items.len());
        for item in raw_items {
            let (name, message, suggest) = match item {
                RawRestrictedProp::Name(name) => (name, None, None),
                RawRestrictedProp::Object { name, message, suggest } => (name, message, suggest),
            };
            let matcher = compile_prop_matcher(&name).map_err(serde::de::Error::custom)?;
            entries.push(RestrictedPropEntry { matcher, message, suggest });
        }
        Ok(Self(Box::new(entries)))
    }

    fn run<'a>(&self, node: &AstNode<'a>, ctx: &LintContext<'a>) {
        if self.0.is_empty() {
            return;
        }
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
                self.check_runtime_props(props_expr.get_inner_expression(), None, ctx);
            }
            AstKind::CallExpression(call)
                if ctx.frameworks_options() == FrameworkOptions::VueSetup
                    && call
                        .callee
                        .get_identifier_reference()
                        .is_some_and(|id| id.name == "defineProps") =>
            {
                if let Some(arg) = call.arguments.first().and_then(|a| a.as_expression()) {
                    self.check_runtime_props(arg.get_inner_expression(), Some(node), ctx);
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
                        let is_string = is_string_property_key(&prop_sig.key);
                        self.report_if_restricted(
                            &name,
                            prop_sig.key.span(),
                            is_string,
                            Some(node),
                            ctx,
                        );
                    });
                }
            }
            _ => {}
        }
    }
}

impl NoRestrictedProps {
    fn check_runtime_props(
        &self,
        expr: &Expression<'_>,
        define_props_node: Option<&AstNode<'_>>,
        ctx: &LintContext<'_>,
    ) {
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
                        Expression::NumericLiteral(lit) => Some(lit.value.to_string()),
                        Expression::BigIntLiteral(lit) => Some(lit.value.to_string()),
                        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
                            tpl.single_quasi().and_then(|q| q.as_str().map(str::to_owned))
                        }
                        _ => None,
                    };
                    if let Some(name) = name {
                        self.report_if_restricted(&name, item.span(), true, define_props_node, ctx);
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
                    let Some(name) = key.static_name().and_then(|n| n.as_str().map(str::to_owned))
                    else {
                        continue;
                    };
                    self.report_if_restricted(
                        &name,
                        key.span(),
                        is_string_property_key(key),
                        define_props_node,
                        ctx,
                    );
                }
            }
            _ => {}
        }
    }

    fn report_if_restricted(
        &self,
        name: &str,
        key_span: Span,
        is_string_key: bool,
        define_props_node: Option<&AstNode<'_>>,
        ctx: &LintContext<'_>,
    ) {
        let Some(entry) = self.0.iter().find(|entry| entry.matcher.matches(name)) else {
            return;
        };
        let message = entry
            .message
            .clone()
            .unwrap_or_else(|| format!("Using `{name}` props is not allowed."));
        let diagnostic = OxcDiagnostic::warn(message).with_label(key_span);

        let Some(suggest) = &entry.suggest else {
            ctx.diagnostic(diagnostic);
            return;
        };

        let replace_text = if is_string_key || !is_simple_ident(suggest) {
            serde_json::to_string(suggest).unwrap_or_default()
        } else {
            suggest.clone()
        };

        let extra_edits = define_props_node
            .map_or_default(|dp| collect_companion_prop_edits(dp, name, &replace_text, ctx));

        ctx.diagnostic_with_suggestion(diagnostic, |fixer| {
            let mut fix = fixer.new_fix_with_capacity(1 + extra_edits.len());
            fix = fix.extend(fixer.replace(key_span, replace_text.clone()));
            for (span, text) in &extra_edits {
                fix = fix.extend(fixer.replace(*span, text.clone()));
            }
            fix.with_message(format!("Instead, change to `{suggest}`."))
        });
    }
}

fn collect_companion_prop_edits(
    define_props_node: &AstNode<'_>,
    prop_name: &str,
    replace_key: &str,
    ctx: &LintContext<'_>,
) -> Vec<(Span, String)> {
    let mut edits = Vec::new();
    let parent = ctx.nodes().parent_node(define_props_node.id());
    let mut var_parent = parent;

    if let AstKind::CallExpression(call) = parent.kind()
        && call.callee.get_identifier_reference().is_some_and(|id| id.name == "withDefaults")
        && let Some(arg) = call.arguments.get(1).and_then(|a| a.as_expression())
        && let Expression::ObjectExpression(defaults_obj) = arg.get_inner_expression()
    {
        if let Some(edit) = find_object_key_edit(defaults_obj, prop_name, replace_key) {
            edits.push(edit);
        }
        var_parent = ctx.nodes().parent_node(parent.id());
    }

    if let AstKind::VariableDeclarator(decl) = var_parent.kind()
        && let BindingPattern::ObjectPattern(obj_pat) = &decl.id
    {
        for prop in &obj_pat.properties {
            if prop.key.is_specific_static_name(prop_name) {
                if prop.shorthand {
                    let pos = prop.value.span().start;
                    edits.push((Span::new(pos, pos), format!("{replace_key}:")));
                } else {
                    edits.push((prop.key.span(), replace_key.to_string()));
                }
            }
        }
    }

    edits
}

fn find_object_key_edit(
    obj: &ObjectExpression<'_>,
    prop_name: &str,
    replace_key: &str,
) -> Option<(Span, String)> {
    for prop_kind in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(prop) = prop_kind
            && prop.key.is_specific_static_name(prop_name)
        {
            if prop.shorthand {
                let pos = prop.value.span().start;
                return Some((Span::new(pos, pos), format!("{replace_key}:")));
            }
            return Some((prop.key.span(), replace_key.to_string()));
        }
    }
    None
}

fn is_string_property_key(key: &PropertyKey<'_>) -> bool {
    matches!(
        key,
        PropertyKey::StaticStringLiteral(_)
            | PropertyKey::StringLiteral(_)
            | PropertyKey::TemplateLiteral(_)
    )
}

fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn compile_prop_matcher(raw: &str) -> Result<PropMatcher, String> {
    if let Some(rest) = raw.strip_prefix('/')
        && let Some(last_slash) = rest.rfind('/')
        && last_slash > 0
    {
        let body = &rest[..last_slash];
        let flags = &rest[last_slash + 1..];
        let mut builder = RegexBuilder::new(body);
        for flag in flags.chars() {
            match flag {
                'i' => {
                    builder.case_insensitive(true);
                }
                'm' => {
                    builder.multi_line(true);
                }
                's' => {
                    builder.dot_matches_new_line(true);
                }
                'g' | 'u' | 'v' | 'y' => {}
                other => return Err(format!("Unsupported regex flag '{other}'")),
            }
        }
        return builder.build().map(PropMatcher::Regex).map_err(|e| e.to_string());
    }
    Ok(PropMatcher::Exact(raw.to_string()))
}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![(
        "export default defineComponent({ props: ['bar'] })",
        Some(serde_json::json!(["foo"])),
    )];
    let fail = vec![
        ("export default defineComponent({ props: ['foo'] })", Some(serde_json::json!(["foo"]))),
        (
            "export default defineComponent({ props: { foo: String } })",
            Some(serde_json::json!([{ "name": "foo", "suggest": "bar" }])),
        ),
    ];
    let fix = vec![(
        "export default defineComponent({ props: { foo: String } })",
        "export default defineComponent({ props: { bar: String } })",
        Some(serde_json::json!([{ "name": "foo", "suggest": "bar" }])),
    )];

    Tester::new(NoRestrictedProps::NAME, NoRestrictedProps::PLUGIN, pass, fail)
        .expect_fix(fix)
        .test();
}
