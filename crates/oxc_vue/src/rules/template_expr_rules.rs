//! Single-pass template JS-expression rules (ESLint core rules wrapped for Vue templates):
//! - `vue/camelcase`
//! - `vue/dot-notation`
//! - `vue/eqeqeq`
//! - `vue/no-console`
//! - `vue/no-constant-condition`
//! - `vue/no-empty-pattern`
//! - `vue/no-implicit-coercion`
//! - `vue/no-loss-of-precision`
//! - `vue/no-negated-condition`
//! - `vue/no-restricted-syntax`
//! - `vue/no-sparse-arrays`
//! - `vue/no-useless-concat`
//! - `vue/object-shorthand`
//! - `vue/prefer-template`
//! - `vue/quote-props`

use lazy_regex::regex::Regex;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrayExpression, ArrayPattern, BinaryExpression, BinaryOperator, BindingIdentifier,
    CallExpression, ComputedMemberExpression, ConditionalExpression, Expression, IfStatement,
    LogicalOperator, MemberExpression, NumericLiteral, ObjectExpression, ObjectPattern,
    ObjectPropertyKind, PropertyKey, Statement, StaticMemberExpression, TemplateLiteral,
    UnaryExpression, UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{AttributeKind, Element, Interpolation, NodeId, NodeKind, Quote, Root},
};
use oxc_parser::{ParseOptions, Source};
use oxc_span::{GetSpan, SourceType};
use phf::{Set, phf_set};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    expr::{parse_expression, split_v_for_raw, unwrap_parens},
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
};

pub const RULE_CAMELCASE: &str = "vue/camelcase";
pub const RULE_DOT_NOTATION: &str = "vue/dot-notation";
pub const RULE_EQEQEQ: &str = "vue/eqeqeq";
pub const RULE_NO_CONSOLE: &str = "vue/no-console";
pub const RULE_NO_CONSTANT_CONDITION: &str = "vue/no-constant-condition";
pub const RULE_NO_EMPTY_PATTERN: &str = "vue/no-empty-pattern";
pub const RULE_NO_IMPLICIT_COERCION: &str = "vue/no-implicit-coercion";
pub const RULE_NO_LOSS_OF_PRECISION: &str = "vue/no-loss-of-precision";
pub const RULE_NO_NEGATED_CONDITION: &str = "vue/no-negated-condition";
pub const RULE_NO_RESTRICTED_SYNTAX: &str = "vue/no-restricted-syntax";
pub const RULE_NO_SPARSE_ARRAYS: &str = "vue/no-sparse-arrays";
pub const RULE_NO_USELESS_CONCAT: &str = "vue/no-useless-concat";
pub const RULE_OBJECT_SHORTHAND: &str = "vue/object-shorthand";
pub const RULE_PREFER_TEMPLATE: &str = "vue/prefer-template";
pub const RULE_QUOTE_PROPS: &str = "vue/quote-props";

static JS_KEYWORDS: Set<&'static str> = phf_set! {
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete",
    "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if",
    "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw",
    "true", "try", "typeof", "var", "void", "while", "with", "yield", "implements", "interface",
    "let", "package", "private", "protected", "public", "static", "await",
};

// ---------------------------------------------------------------------------
// Options structs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CamelcaseProperties {
    Always,
    Never,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawCamelcaseOptions {
    properties: CamelcaseProperties,
    ignore_destructuring: bool,
    ignore_imports: bool,
    ignore_globals: bool,
    allow: Vec<String>,
}

impl Default for RawCamelcaseOptions {
    fn default() -> Self {
        Self {
            properties: CamelcaseProperties::Always,
            ignore_destructuring: false,
            ignore_imports: false,
            ignore_globals: false,
            allow: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CamelcaseOptions {
    pub properties: CamelcaseProperties,
    pub ignore_destructuring: bool,
    pub allow: Vec<Regex>,
}

impl Default for CamelcaseOptions {
    fn default() -> Self {
        Self {
            properties: CamelcaseProperties::Always,
            ignore_destructuring: false,
            allow: Vec::new(),
        }
    }
}

impl CamelcaseOptions {
    /// Parse ESLint `camelcase` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let parsed: RawCamelcaseOptions = parse_single_object(raw)?;
        let allow = parsed
            .allow
            .iter()
            .map(|p| Regex::new(&format!("^(?:{p})$")).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            properties: parsed.properties,
            ignore_destructuring: parsed.ignore_destructuring,
            allow,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawDotNotationOptions {
    allow_keywords: bool,
    allow_pattern: Option<String>,
}

impl Default for RawDotNotationOptions {
    fn default() -> Self {
        Self { allow_keywords: true, allow_pattern: None }
    }
}

#[derive(Debug, Clone)]
pub struct DotNotationOptions {
    pub allow_keywords: bool,
    pub allow_pattern: Option<Regex>,
}

impl Default for DotNotationOptions {
    fn default() -> Self {
        Self { allow_keywords: true, allow_pattern: None }
    }
}

impl DotNotationOptions {
    /// Parse ESLint `dot-notation` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let parsed: RawDotNotationOptions = parse_single_object(raw)?;
        let allow_pattern = parsed
            .allow_pattern
            .filter(|s| !s.is_empty())
            .map(|s| Regex::new(&s).map_err(|e| e.to_string()))
            .transpose()?;
        Ok(Self { allow_keywords: parsed.allow_keywords, allow_pattern })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EqeqeqMode {
    #[default]
    Always,
    Smart,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EqeqeqNullMode {
    #[default]
    Always,
    Never,
    Ignore,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawEqeqeqSecond {
    null: EqeqeqNullMode,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EqeqeqOptions {
    pub mode: EqeqeqMode,
    pub null_mode: EqeqeqNullMode,
}

impl EqeqeqOptions {
    /// Parse ESLint `eqeqeq` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                mode: serde_json::from_value(first.clone()).map_err(|e| e.to_string())?,
                null_mode: EqeqeqNullMode::Always,
            }),
            [first, second] => {
                let mode: EqeqeqMode =
                    serde_json::from_value(first.clone()).map_err(|e| e.to_string())?;
                if mode == EqeqeqMode::Smart {
                    return Err("`eqeqeq` does not accept a second option with 'smart'.".to_string());
                }
                let sec: RawEqeqeqSecond =
                    serde_json::from_value(second.clone()).map_err(|e| e.to_string())?;
                Ok(Self { mode, null_mode: sec.null })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawNoConsoleOptions {
    allow: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoConsoleOptions {
    pub allow: FxHashSet<String>,
}

impl NoConsoleOptions {
    /// Parse ESLint `no-console` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let parsed: RawNoConsoleOptions = parse_single_object(raw)?;
        Ok(Self { allow: parsed.allow.into_iter().collect() })
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoConstantConditionOptions;

impl NoConstantConditionOptions {
    /// Parse ESLint `no-constant-condition` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self);
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let Some(obj) = raw[0].as_object() else {
            return Err("Expected options object for no-constant-condition.".to_string());
        };
        for key in obj.keys() {
            if key != "checkLoops" {
                return Err(format!("Unknown option '{key}'."));
            }
        }
        Ok(Self)
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NoEmptyPatternOptions {
    pub allow_object_patterns_as_parameters: bool,
}

impl NoEmptyPatternOptions {
    /// Parse ESLint `no-empty-pattern` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        parse_single_object(raw)
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[expect(clippy::struct_excessive_bools, reason = "matches ESLint no-implicit-coercion schema")]
struct RawNoImplicitCoercionOptions {
    boolean: bool,
    number: bool,
    string: bool,
    disallow_template_shorthand: bool,
    allow: Vec<String>,
}

impl Default for RawNoImplicitCoercionOptions {
    fn default() -> Self {
        Self {
            boolean: true,
            number: true,
            string: true,
            disallow_template_shorthand: false,
            allow: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
#[expect(clippy::struct_excessive_bools, reason = "matches ESLint no-implicit-coercion schema")]
pub struct NoImplicitCoercionOptions {
    pub boolean: bool,
    pub number: bool,
    pub string: bool,
    pub disallow_template_shorthand: bool,
    pub allow: FxHashSet<String>,
}

impl Default for NoImplicitCoercionOptions {
    fn default() -> Self {
        Self {
            boolean: true,
            number: true,
            string: true,
            disallow_template_shorthand: false,
            allow: FxHashSet::default(),
        }
    }
}

impl NoImplicitCoercionOptions {
    /// Parse ESLint `no-implicit-coercion` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let parsed: RawNoImplicitCoercionOptions = parse_single_object(raw)?;
        for op in &parsed.allow {
            if !matches!(op.as_str(), "~" | "!!" | "+" | "- -" | "-" | "*") {
                return Err(format!("Unknown allow operator '{op}'."));
            }
        }
        Ok(Self {
            boolean: parsed.boolean,
            number: parsed.number,
            string: parsed.string,
            disallow_template_shorthand: parsed.disallow_template_shorthand,
            allow: parsed.allow.into_iter().collect(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct RestrictedSyntaxEntry {
    pub selector: String,
    pub message: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoRestrictedSyntaxOptions {
    pub entries: Vec<RestrictedSyntaxEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRestrictedSyntaxObj {
    selector: String,
    message: Option<String>,
}

impl NoRestrictedSyntaxOptions {
    /// Parse ESLint variadic `no-restricted-syntax` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if let Some(s) = item.as_str() {
                entries.push(RestrictedSyntaxEntry { selector: s.to_string(), message: None });
            } else {
                let obj: RawRestrictedSyntaxObj =
                    serde_json::from_value(item.clone()).map_err(|e| e.to_string())?;
                entries.push(RestrictedSyntaxEntry {
                    selector: obj.selector,
                    message: obj.message,
                });
            }
        }
        Ok(Self { entries })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ObjectShorthandMode {
    #[default]
    Always,
    Methods,
    Properties,
    Never,
    Consistent,
    ConsistentAsNeeded,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RawObjectShorthandSecond {
    avoid_quotes: bool,
    ignore_constructors: bool,
    methods_ignore_pattern: Option<String>,
    avoid_explicit_return_arrows: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ObjectShorthandOptions {
    pub mode: ObjectShorthandMode,
    pub avoid_quotes: bool,
    pub ignore_constructors: bool,
    pub methods_ignore_pattern: Option<Regex>,
    pub avoid_explicit_return_arrows: bool,
}

impl ObjectShorthandOptions {
    /// Parse ESLint `object-shorthand` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                mode: serde_json::from_value(first.clone()).map_err(|e| e.to_string())?,
                ..Self::default()
            }),
            [first, second] => {
                let mode: ObjectShorthandMode =
                    serde_json::from_value(first.clone()).map_err(|e| e.to_string())?;
                let sec: RawObjectShorthandSecond =
                    serde_json::from_value(second.clone()).map_err(|e| e.to_string())?;
                let methods_ignore_pattern = sec
                    .methods_ignore_pattern
                    .map(|p| Regex::new(&p).map_err(|e| e.to_string()))
                    .transpose()?;
                Ok(Self {
                    mode,
                    avoid_quotes: sec.avoid_quotes,
                    ignore_constructors: sec.ignore_constructors,
                    methods_ignore_pattern,
                    avoid_explicit_return_arrows: sec.avoid_explicit_return_arrows,
                })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuotePropsMode {
    #[default]
    Always,
    AsNeeded,
    Consistent,
    ConsistentAsNeeded,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuotePropsFlags {
    pub keywords: bool,
    pub unnecessary: bool,
    pub numbers: bool,
}

impl Default for QuotePropsFlags {
    fn default() -> Self {
        Self { keywords: false, unnecessary: true, numbers: false }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct QuotePropsOptions {
    pub mode: QuotePropsMode,
    pub flags: QuotePropsFlags,
}

impl QuotePropsOptions {
    /// Parse ESLint `quote-props` options.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[Value]) -> Result<Self, String> {
        match raw {
            [] => Ok(Self::default()),
            [first] => Ok(Self {
                mode: serde_json::from_value(first.clone()).map_err(|e| e.to_string())?,
                flags: QuotePropsFlags::default(),
            }),
            [first, second] => {
                let mode: QuotePropsMode =
                    serde_json::from_value(first.clone()).map_err(|e| e.to_string())?;
                let flags: QuotePropsFlags =
                    serde_json::from_value(second.clone()).map_err(|e| e.to_string())?;
                Ok(Self { mode, flags })
            }
            _ => Err(format!("Expected at most 2 options, received {}.", raw.len())),
        }
    }
}

// ---------------------------------------------------------------------------
// Config & Entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "one enable field per template expression rule")]
pub struct TemplateExprConfig {
    pub camelcase: Option<CamelcaseOptions>,
    pub dot_notation: Option<DotNotationOptions>,
    pub eqeqeq: Option<EqeqeqOptions>,
    pub no_console: Option<NoConsoleOptions>,
    pub no_constant_condition: Option<NoConstantConditionOptions>,
    pub no_empty_pattern: Option<NoEmptyPatternOptions>,
    pub no_implicit_coercion: Option<NoImplicitCoercionOptions>,
    pub no_loss_of_precision: bool,
    pub no_negated_condition: bool,
    pub no_restricted_syntax: Option<NoRestrictedSyntaxOptions>,
    pub no_sparse_arrays: bool,
    pub no_useless_concat: bool,
    pub object_shorthand: Option<ObjectShorthandOptions>,
    pub prefer_template: bool,
    pub quote_props: Option<QuotePropsOptions>,
}

impl TemplateExprConfig {
    pub const fn any_enabled(&self) -> bool {
        self.camelcase.is_some()
            || self.dot_notation.is_some()
            || self.eqeqeq.is_some()
            || self.no_console.is_some()
            || self.no_constant_condition.is_some()
            || self.no_empty_pattern.is_some()
            || self.no_implicit_coercion.is_some()
            || self.no_loss_of_precision
            || self.no_negated_condition
            || self.no_restricted_syntax.is_some()
            || self.no_sparse_arrays
            || self.no_useless_concat
            || self.object_shorthand.is_some()
            || self.prefer_template
            || self.quote_props.is_some()
    }
}

pub fn check(doc: &SfcDocument<'_>, config: &TemplateExprConfig, out: &mut Vec<Finding>) {
    if !config.any_enabled() {
        return;
    }
    if let Some(root) = &doc.root
        && let Some(template) = &doc.template
        && let Some(template_id) = template.node_id
    {
        walk_children(root, template_id, doc.source, config, out);
    }
    for style in &doc.styles {
        check_style_v_bind_expressions(style.content, style.content_span.start, config, out);
    }
}

fn check_style_v_bind_expressions(
    content: &str,
    base: u32,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Skip CSS block comments `/* ... */`.
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(end) = content[i + 2..].find("*/") {
                i += 2 + end + 2;
                continue;
            }
            break;
        }
        if content[i..].starts_with("v-bind(") {
            let prev_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'-' || bytes[i - 1] == b'_');
            if !prev_ident {
                let inner_start = i + "v-bind(".len();
                let mut depth = 1usize;
                let mut j = inner_start;
                let mut quote: Option<u8> = None;
                while j < bytes.len() && depth > 0 {
                    let b = bytes[j];
                    if let Some(q) = quote {
                        if b == b'\\' && j + 1 < bytes.len() {
                            j += 2;
                            continue;
                        }
                        if b == q {
                            quote = None;
                        }
                    } else {
                        match b {
                            b'\'' | b'"' | b'`' => quote = Some(b),
                            b'(' => depth += 1,
                            b')' => depth -= 1,
                            _ => {}
                        }
                    }
                    if depth > 0 {
                        j += 1;
                    }
                }
                if depth == 0 {
                    let raw = &content[inner_start..j];
                    let trimmed = raw.trim();
                    let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
                    let (expr_str, expr_offset, html_quote) = if trimmed.len() >= 2
                        && ((trimmed.starts_with('\'') && trimmed.ends_with('\''))
                            || (trimmed.starts_with('"') && trimmed.ends_with('"')))
                    {
                        let q = if trimmed.starts_with('\'') { '\'' } else { '"' };
                        (&trimmed[1..trimmed.len() - 1], inner_start + rel + 1, Some(q))
                    } else {
                        (trimmed, inner_start + rel, None)
                    };
                    let expr_base = base + u32::try_from(expr_offset).unwrap_or(0);
                    run_on_str_expression(
                        expr_str,
                        expr_base,
                        ExprContext {
                            html_quote,
                            is_dynamic_arg: false,
                            is_conditional_directive: false,
                            is_mustache: false,
                        },
                        false,
                        config,
                        out,
                    );
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
}

#[derive(Clone, Copy)]
struct ExprContext {
    html_quote: Option<char>,
    is_dynamic_arg: bool,
    is_conditional_directive: bool,
    is_mustache: bool,
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                let expr_span = Interpolation::expression(node.span);
                run_on_expression(
                    expr_span,
                    source,
                    ExprContext {
                        html_quote: None,
                        is_dynamic_arg: false,
                        is_conditional_directive: false,
                        is_mustache: true,
                    },
                    false,
                    config,
                    out,
                );
            }
            NodeKind::Element(element) => {
                if has_v_pre(element, source) {
                    continue;
                }
                check_element_expressions(element, source, config, out);
                walk_children(root, id, source, config, out);
            }
            _ => {}
        }
    }
}

fn check_element_expressions(
    element: &Element<'_>,
    source: &str,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    for attr in &element.attributes {
        match &attr.kind {
            AttributeKind::Vue(dir) => {
                let canon = canonical_directive_name(dir.name.slice(source));

                if let Some(arg) = dir.argument
                    && arg.dynamic
                {
                    let raw = arg.span.slice(source);
                    if raw.starts_with('[') && raw.ends_with(']') && raw.len() >= 2 {
                        run_on_expression(
                            Span::new(arg.span.start + 1, arg.span.end - 1),
                            source,
                            ExprContext {
                                html_quote: None,
                                is_dynamic_arg: true,
                                is_conditional_directive: false,
                                is_mustache: false,
                            },
                            false,
                            config,
                            out,
                        );
                    }
                }

                let Some(val) = attr.value else {
                    continue;
                };
                let html_quote = match val.quote {
                    Quote::Double => Some('"'),
                    Quote::Single => Some('\''),
                    _ => None,
                };
                let ctx = ExprContext {
                    html_quote,
                    is_dynamic_arg: false,
                    is_conditional_directive: matches!(canon, "if" | "else-if" | "show"),
                    is_mustache: false,
                };

                match canon {
                    "for" => {
                        let raw = val.span.slice(source);
                        if let Some((lhs, rhs)) = split_v_for_raw(raw) {
                            let lhs_trimmed = lhs.trim();
                            let inner = lhs_trimmed
                                .strip_prefix('(')
                                .and_then(|s| s.strip_suffix(')'))
                                .unwrap_or(lhs_trimmed);
                            let lhs_rel = inner.as_ptr() as usize - raw.as_ptr() as usize;
                            run_on_params(
                                inner,
                                val.span.start + u32::try_from(lhs_rel).unwrap_or(0),
                                ctx,
                                config,
                                out,
                            );

                            let rhs_rel = rhs.as_ptr() as usize - raw.as_ptr() as usize;
                            run_on_expression(
                                Span::new(
                                    val.span.start + u32::try_from(rhs_rel).unwrap_or(0),
                                    val.span.start + u32::try_from(rhs_rel + rhs.len()).unwrap_or(0),
                                ),
                                source,
                                ctx,
                                false,
                                config,
                                out,
                            );
                        }
                    }
                    "slot" => {
                        let raw = val.span.slice(source);
                        let trimmed = raw.trim();
                        let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
                        run_on_params(
                            trimmed,
                            val.span.start + u32::try_from(rel).unwrap_or(0),
                            ctx,
                            config,
                            out,
                        );
                    }
                    "on" => {
                        run_on_expression(val.span, source, ctx, true, config, out);
                    }
                    _ => {
                        run_on_expression(val.span, source, ctx, false, config, out);
                    }
                }
            }
            AttributeKind::Plain
                if matches!(attr.name.slice(source), "slot-scope" | "scope") =>
            {
                if let Some(val) = attr.value {
                    let raw = val.span.slice(source);
                    let trimmed = raw.trim();
                    let rel = trimmed.as_ptr() as usize - raw.as_ptr() as usize;
                    let html_quote = match val.quote {
                        Quote::Double => Some('"'),
                        Quote::Single => Some('\''),
                        _ => None,
                    };
                    run_on_params(
                        trimmed,
                        val.span.start + u32::try_from(rel).unwrap_or(0),
                        ExprContext {
                            html_quote,
                            is_dynamic_arg: false,
                            is_conditional_directive: false,
                            is_mustache: false,
                        },
                        config,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}

fn run_on_expression(
    span: Span,
    source: &str,
    ctx: ExprContext,
    is_event_handler: bool,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    let raw = span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    run_on_str_expression(trimmed, base, ctx, is_event_handler, config, out);
}

fn run_on_str_expression(
    trimmed: &str,
    base: u32,
    ctx: ExprContext,
    is_event_handler: bool,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    if trimmed.is_empty() {
        return;
    }
    let allocator = Allocator::default();

    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        if ctx.is_conditional_directive
            && config.no_constant_condition.is_some()
            && is_constant_condition_expr(&expr)
        {
            let s = unwrap_parens(&expr).span();
            out.push(Finding {
                rule: RULE_NO_CONSTANT_CONDITION,
                message: "Unexpected constant condition.".to_string(),
                start: base + s.start,
                end: base + s.end,
                edits: Vec::new(),
            });
        }
        let mut visitor = TemplateExprVisitor {
            src: trimmed,
            base,
            prefix_len: 0,
            ctx,
            config,
            out,
            in_destructuring_pattern: false,
            in_division_left: false,
            ancestor_call_callees: Vec::new(),
        };
        visitor.visit_expression(&expr);
        return;
    }

    if is_event_handler {
        let parsed = Source::from_str(trimmed, SourceType::ts(), &allocator).parse_with_options(
            ParseOptions { allow_return_outside_function: true, ..ParseOptions::default() },
        );
        if parsed.diagnostics.is_empty() {
            let mut visitor = TemplateExprVisitor {
                src: trimmed,
                base,
                prefix_len: 0,
                ctx,
                config,
                out,
                in_destructuring_pattern: false,
                in_division_left: false,
                ancestor_call_callees: Vec::new(),
            };
            visitor.visit_program(&parsed.program);
        }
    }
}

fn run_on_params(
    params: &str,
    base: u32,
    ctx: ExprContext,
    config: &TemplateExprConfig,
    out: &mut Vec<Finding>,
) {
    if params.is_empty() {
        return;
    }
    let wrapped = format!("function _({params}) {{}}");
    let allocator = Allocator::default();
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    if let Some(Statement::FunctionDeclaration(func)) = parsed.program.body.first() {
        let mut visitor = TemplateExprVisitor {
            src: &wrapped,
            base,
            prefix_len: 11,
            ctx,
            config,
            out,
            in_destructuring_pattern: false,
            in_division_left: false,
            ancestor_call_callees: Vec::new(),
        };
        for param in &func.params.items {
            visitor.visit_formal_parameter(param);
        }
    }
}

// ---------------------------------------------------------------------------
// Unified AST Visitor
// ---------------------------------------------------------------------------

struct TemplateExprVisitor<'a> {
    src: &'a str,
    base: u32,
    prefix_len: u32,
    ctx: ExprContext,
    config: &'a TemplateExprConfig,
    out: &'a mut Vec<Finding>,
    in_destructuring_pattern: bool,
    in_division_left: bool,
    ancestor_call_callees: Vec<Option<String>>,
}

impl TemplateExprVisitor<'_> {
    fn map_span(&self, span: oxc_span::Span) -> (u32, u32) {
        (
            self.base + span.start.saturating_sub(self.prefix_len),
            self.base + span.end.saturating_sub(self.prefix_len),
        )
    }

    fn slice(&self, span: oxc_span::Span) -> &str {
        &self.src[span.start as usize..span.end as usize]
    }

    fn check_restricted_syntax(&mut self, node_type: &str, span: oxc_span::Span, detail: Option<&str>) {
        let Some(opts) = &self.config.no_restricted_syntax else {
            return;
        };
        for entry in &opts.entries {
            if matches_restricted_selector(
                &entry.selector,
                node_type,
                detail,
                self.ctx.is_mustache,
                &self.ancestor_call_callees,
            ) {
                let (start, end) = self.map_span(span);
                let message = entry
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("Using '{}' is not allowed.", entry.selector));
                self.out.push(Finding {
                    rule: RULE_NO_RESTRICTED_SYNTAX,
                    message,
                    start,
                    end,
                    edits: Vec::new(),
                });
            }
        }
    }

    fn check_camelcase_ident(&mut self, name: &str, span: oxc_span::Span, is_property: bool) {
        let Some(opts) = &self.config.camelcase else {
            return;
        };
        if is_property && opts.properties == CamelcaseProperties::Never {
            return;
        }
        if self.in_destructuring_pattern && opts.ignore_destructuring {
            return;
        }
        if is_underscored_non_camel(name) && !opts.allow.iter().any(|re| re.is_match(name)) {
            let (start, end) = self.map_span(span);
            self.out.push(Finding {
                rule: RULE_CAMELCASE,
                message: format!("Identifier '{name}' is not in camel case."),
                start,
                end,
                edits: Vec::new(),
            });
        }
    }
}

impl<'a> Visit<'a> for TemplateExprVisitor<'_> {
    fn visit_binding_identifier(&mut self, ident: &BindingIdentifier<'a>) {
        self.check_camelcase_ident(ident.name.as_str(), ident.span, false);
        self.check_restricted_syntax("Identifier", ident.span, Some(ident.name.as_str()));
    }

    fn visit_object_pattern(&mut self, pat: &ObjectPattern<'a>) {
        if let Some(opts) = self.config.no_empty_pattern
            && pat.properties.is_empty()
            && pat.rest.is_none()
            && !opts.allow_object_patterns_as_parameters
        {
            let (start, end) = self.map_span(pat.span);
            self.out.push(Finding {
                rule: RULE_NO_EMPTY_PATTERN,
                message: "Unexpected empty object pattern.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        if let Some(opts) = self.config.quote_props
            && !self.ctx.is_dynamic_arg
            && matches!(opts.mode, QuotePropsMode::Always | QuotePropsMode::AsNeeded)
        {
            self.check_quote_props_pattern(pat, opts);
        }
        let prev = self.in_destructuring_pattern;
        self.in_destructuring_pattern = true;
        walk::walk_object_pattern(self, pat);
        self.in_destructuring_pattern = prev;
    }

    fn visit_array_pattern(&mut self, pat: &ArrayPattern<'a>) {
        if self.config.no_empty_pattern.is_some() && pat.elements.is_empty() && pat.rest.is_none() {
            let (start, end) = self.map_span(pat.span);
            self.out.push(Finding {
                rule: RULE_NO_EMPTY_PATTERN,
                message: "Unexpected empty array pattern.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        let prev = self.in_destructuring_pattern;
        self.in_destructuring_pattern = true;
        walk::walk_array_pattern(self, pat);
        self.in_destructuring_pattern = prev;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Some(opts) = &self.config.no_console
            && let Expression::Identifier(obj_id) = unwrap_parens(&member.object)
            && obj_id.name == "console"
            && !opts.allow.contains(member.property.name.as_str())
        {
            let (start, end) = self.map_span(obj_id.span);
            self.out.push(Finding {
                rule: RULE_NO_CONSOLE,
                message: "Unexpected console statement.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }

        let prop = member.property.name.as_str();
        self.check_restricted_syntax("MemberExpression", member.span, Some(prop));
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if let Some(opts) = &self.config.no_console
            && let Expression::Identifier(obj_id) = unwrap_parens(&member.object)
            && obj_id.name == "console"
        {
            let allowed = match unwrap_parens(&member.expression) {
                Expression::StringLiteral(lit) => {
                    lit.value.as_str().is_some_and(|s| opts.allow.contains(s))
                }
                _ => false,
            };
            if !allowed {
                let (start, end) = self.map_span(obj_id.span);
                self.out.push(Finding {
                    rule: RULE_NO_CONSOLE,
                    message: "Unexpected console statement.".to_string(),
                    start,
                    end,
                    edits: Vec::new(),
                });
            }
        }

        if let Some(opts) = &self.config.dot_notation {
            let static_key: Option<(&str, oxc_span::Span)> = match unwrap_parens(&member.expression)
            {
                Expression::StringLiteral(lit) => lit.value.as_str().map(|s| (s, lit.span)),
                Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => tpl
                    .quasis
                    .first()
                    .and_then(|q| q.value.cooked.as_ref().and_then(|c| c.as_str()))
                    .map(|s| (s, tpl.span)),
                _ => None,
            };
            if let Some((prop_name, key_span)) = static_key
                && is_valid_dot_ident(prop_name, opts.allow_keywords)
                && !opts.allow_pattern.as_ref().is_some_and(|re| re.is_match(prop_name))
            {
                let (start, end) = self.map_span(key_span);
                let obj_text = self.slice(member.object.span());
                let is_decimal_int =
                    matches!(unwrap_parens(&member.object), Expression::NumericLiteral(_))
                        && !obj_text.contains('.')
                        && obj_text.bytes().all(|b| b.is_ascii_digit());
                let sep = if member.optional {
                    "?."
                } else if is_decimal_int {
                    " ."
                } else {
                    "."
                };
                let (fix_start, fix_end) =
                    self.map_span(oxc_span::Span::new(member.object.span().end, member.span.end));
                self.out.push(Finding {
                    rule: RULE_DOT_NOTATION,
                    message: format!("[{prop_name:?}] is better written in dot notation."),
                    start,
                    end,
                    edits: vec![Edit {
                        start: fix_start,
                        end: fix_end,
                        text: format!("{sep}{prop_name}"),
                    }],
                });
            }
        }

        self.check_restricted_syntax("MemberExpression", member.span, None);
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_binary_expression(&mut self, bin: &BinaryExpression<'a>) {
        // `vue/eqeqeq`
        if let Some(opts) = self.config.eqeqeq
            && matches!(bin.operator, BinaryOperator::Equality | BinaryOperator::Inequality)
        {
            let is_null_cmp = matches!(unwrap_parens(&bin.left), Expression::NullLiteral(_))
                || matches!(unwrap_parens(&bin.right), Expression::NullLiteral(_));
            let is_typeof_cmp = is_typeof(&bin.left) || is_typeof(&bin.right);
            let is_same_lit_type =
                literal_type_tag(&bin.left).is_some() && literal_type_tag(&bin.left) == literal_type_tag(&bin.right);

            let skip = match opts.mode {
                EqeqeqMode::Smart => is_null_cmp || is_typeof_cmp || is_same_lit_type,
                EqeqeqMode::Always => {
                    is_null_cmp && matches!(opts.null_mode, EqeqeqNullMode::Ignore | EqeqeqNullMode::Never)
                }
            };
            if !skip {
                let expected = if bin.operator == BinaryOperator::Equality { "===" } else { "!==" };
                let actual = bin.operator.as_str();
                let op_span = find_operator_span(self.src, bin.left.span().end, bin.right.span().start, actual);
                let (start, end) = self.map_span(op_span);
                let can_fix = is_typeof_cmp || is_same_lit_type;
                let edits = if can_fix {
                    vec![Edit { start, end, text: expected.to_string() }]
                } else {
                    Vec::new()
                };
                self.out.push(Finding {
                    rule: RULE_EQEQEQ,
                    message: format!("Expected '{expected}' and instead saw '{actual}'."),
                    start,
                    end,
                    edits,
                });
            }
        } else if let Some(opts) = self.config.eqeqeq
            && opts.mode == EqeqeqMode::Always
            && opts.null_mode == EqeqeqNullMode::Never
            && matches!(bin.operator, BinaryOperator::StrictEquality | BinaryOperator::StrictInequality)
            && (matches!(unwrap_parens(&bin.left), Expression::NullLiteral(_))
                || matches!(unwrap_parens(&bin.right), Expression::NullLiteral(_)))
        {
            let expected = if bin.operator == BinaryOperator::StrictEquality { "==" } else { "!=" };
            let actual = bin.operator.as_str();
            let op_span = find_operator_span(self.src, bin.left.span().end, bin.right.span().start, actual);
            let (start, end) = self.map_span(op_span);
            self.out.push(Finding {
                rule: RULE_EQEQEQ,
                message: format!("Expected '{expected}' and instead saw '{actual}'."),
                start,
                end,
                edits: vec![Edit { start, end, text: expected.to_string() }],
            });
        }

        // `vue/no-implicit-coercion` (binary `* 1`, `1 *`, `"" +`, `+ ""`)
        if let Some(opts) = &self.config.no_implicit_coercion {
            self.check_implicit_coercion_binary(bin, opts);
        }

        // `vue/no-useless-concat`
        if self.config.no_useless_concat && bin.operator == BinaryOperator::Addition {
            let left_str = rightmost_add_string(&bin.left);
            let right_str = leftmost_add_string(&bin.right);
            if let (Some(ls), Some(rs)) = (left_str, right_str) {
                let between = &self.src[ls.end as usize..rs.start as usize];
                if !between.contains('\n') && !between.contains('\r') {
                    let op_span = find_operator_span(self.src, ls.end, rs.start, "+");
                    let (start, end) = self.map_span(op_span);
                    self.out.push(Finding {
                        rule: RULE_NO_USELESS_CONCAT,
                        message: "Unexpected string concatenation of literals.".to_string(),
                        start,
                        end,
                        edits: Vec::new(),
                    });
                }
            }
        }

        // `vue/prefer-template` (handle top-level `+` chain only, avoiding duplicate reports on inner `+`)
        if self.config.prefer_template && bin.operator == BinaryOperator::Addition {
            self.check_prefer_template_root(bin);
        }

        self.check_restricted_syntax("BinaryExpression", bin.span, Some(bin.operator.as_str()));
        let prev_div = self.in_division_left;
        self.in_division_left = bin.operator == BinaryOperator::Division;
        self.visit_expression(&bin.left);
        self.in_division_left = false;
        self.visit_expression(&bin.right);
        self.in_division_left = prev_div;
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if let Some(opts) = &self.config.no_implicit_coercion {
            self.check_implicit_coercion_unary(unary, opts);
        }
        self.check_restricted_syntax("UnaryExpression", unary.span, Some(unary.operator.as_str()));
        walk::walk_unary_expression(self, unary);
    }

    fn visit_template_literal(&mut self, tpl: &TemplateLiteral<'a>) {
        if let Some(opts) = &self.config.no_implicit_coercion
            && opts.disallow_template_shorthand
            && tpl.expressions.len() == 1
            && tpl.quasis.len() == 2
            && tpl.quasis[0].value.raw.is_empty()
            && tpl.quasis[1].value.raw.is_empty()
        {
            let inner = &tpl.expressions[0];
            if !is_string_typed_expr(inner) {
                let (start, end) = self.map_span(tpl.span);
                let arg_text = self.slice(inner.span());
                self.out.push(Finding {
                    rule: RULE_NO_IMPLICIT_COERCION,
                    message: format!("use `String({arg_text})` instead."),
                    start,
                    end,
                    edits: vec![Edit { start, end, text: format!("String({arg_text})") }],
                });
            }
        }
        self.check_restricted_syntax("TemplateLiteral", tpl.span, None);
        walk::walk_template_literal(self, tpl);
    }

    fn visit_conditional_expression(&mut self, cond: &ConditionalExpression<'a>) {
        if self.config.no_constant_condition.is_some() && is_constant_condition_expr(&cond.test) {
            let (start, end) = self.map_span(cond.test.span());
            self.out.push(Finding {
                rule: RULE_NO_CONSTANT_CONDITION,
                message: "Unexpected constant condition.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }

        if self.config.no_negated_condition && is_negated_expr(&cond.test) {
            let (start, end) = self.map_span(cond.span);
            self.out.push(Finding {
                rule: RULE_NO_NEGATED_CONDITION,
                message: "Unexpected negated condition.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }

        self.check_restricted_syntax("ConditionalExpression", cond.span, None);
        walk::walk_conditional_expression(self, cond);
    }

    fn visit_if_statement(&mut self, stmt: &IfStatement<'a>) {
        if self.config.no_constant_condition.is_some() && is_constant_condition_expr(&stmt.test) {
            let (start, end) = self.map_span(stmt.test.span());
            self.out.push(Finding {
                rule: RULE_NO_CONSTANT_CONDITION,
                message: "Unexpected constant condition.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        if self.config.no_negated_condition
            && stmt.alternate.is_some()
            && !matches!(stmt.alternate, Some(Statement::IfStatement(_)))
            && is_negated_expr(&stmt.test)
        {
            let (start, end) = self.map_span(stmt.span);
            self.out.push(Finding {
                rule: RULE_NO_NEGATED_CONDITION,
                message: "Unexpected negated condition.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        walk::walk_if_statement(self, stmt);
    }

    fn visit_numeric_literal(&mut self, lit: &NumericLiteral<'a>) {
        if self.config.no_loss_of_precision
            && let Some(raw) = &lit.raw
            && loses_precision(raw.as_str(), lit.value)
        {
            let (start, end) = self.map_span(lit.span);
            self.out.push(Finding {
                rule: RULE_NO_LOSS_OF_PRECISION,
                message: "This number literal will lose precision at runtime.".to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        self.check_restricted_syntax("Literal", lit.span, None);
    }

    fn visit_array_expression(&mut self, arr: &ArrayExpression<'a>) {
        if self.config.no_sparse_arrays {
            for el in &arr.elements {
                if let oxc_ast::ast::ArrayExpressionElement::Elision(elision) = el {
                    let (start, end) = self.map_span(elision.span);
                    self.out.push(Finding {
                        rule: RULE_NO_SPARSE_ARRAYS,
                        message: "Unexpected comma in middle of array.".to_string(),
                        start,
                        end,
                        edits: Vec::new(),
                    });
                }
            }
        }
        self.check_restricted_syntax("ArrayExpression", arr.span, None);
        walk::walk_array_expression(self, arr);
    }

    fn visit_object_expression(&mut self, obj: &ObjectExpression<'a>) {
        if let Some(opts) = &self.config.object_shorthand {
            self.check_object_shorthand(obj, opts);
        }
        if let Some(opts) = self.config.quote_props
            && !self.ctx.is_dynamic_arg
        {
            self.check_quote_props(obj, opts);
        }
        if self.config.camelcase.is_some() {
            for prop in &obj.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = prop
                    && !p.key.is_computed()
                    && let PropertyKey::StaticIdentifier(id) = &p.key
                {
                    self.check_camelcase_ident(id.name.as_str(), id.span, true);
                }
            }
        }
        self.check_restricted_syntax("ObjectExpression", obj.span, None);
        walk::walk_object_expression(self, obj);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee_name = match &call.callee {
            Expression::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        };
        self.check_restricted_syntax("CallExpression", call.span, callee_name);
        if let Some(opts) = &self.config.no_restricted_syntax {
            for entry in &opts.entries {
                if let Some((nth, ne_val)) = parse_call_nth_child_selector(&entry.selector)
                    && let Some(arg) = call.arguments.get(nth.saturating_sub(1))
                {
                    let matches_ne = match arg.as_expression().map(unwrap_parens) {
                        Some(Expression::BooleanLiteral(b)) => {
                            (if b.value { "true" } else { "false" }) != ne_val
                        }
                        Some(Expression::StringLiteral(s)) => s.value.as_str() != Some(ne_val),
                        _ => true,
                    };
                    if matches_ne {
                        let (start, end) = self.map_span(arg.span());
                        let message = entry
                            .message
                            .clone()
                            .unwrap_or_else(|| format!("Using '{}' is not allowed.", entry.selector));
                        self.out.push(Finding {
                            rule: RULE_NO_RESTRICTED_SYNTAX,
                            message,
                            start,
                            end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
        }
        self.ancestor_call_callees.push(callee_name.map(str::to_string));
        walk::walk_call_expression(self, call);
        self.ancestor_call_callees.pop();
    }
}

impl TemplateExprVisitor<'_> {
    fn check_implicit_coercion_unary(
        &mut self,
        unary: &UnaryExpression<'_>,
        opts: &NoImplicitCoercionOptions,
    ) {
        match unary.operator {
            UnaryOperator::LogicalNot if opts.boolean && !opts.allow.contains("!!") => {
                if let Expression::UnaryExpression(inner) = unwrap_parens(&unary.argument)
                    && inner.operator == UnaryOperator::LogicalNot
                {
                    let target = unwrap_parens(&inner.argument);
                    let arg_text = self.slice(target.span());
                    let (start, end) = self.map_span(unary.span);
                    self.out.push(Finding {
                        rule: RULE_NO_IMPLICIT_COERCION,
                        message: format!("use `Boolean({arg_text})` instead."),
                        start,
                        end,
                        edits: vec![Edit { start, end, text: format!("Boolean({arg_text})") }],
                    });
                }
            }
            UnaryOperator::BitwiseNot if opts.boolean && !opts.allow.contains("~") => {
                if let Expression::CallExpression(call) = unwrap_parens(&unary.argument)
                    && is_index_of_call(call)
                {
                    let arg_text = self.slice(call.span);
                    let (start, end) = self.map_span(unary.span);
                    self.out.push(Finding {
                        rule: RULE_NO_IMPLICIT_COERCION,
                        message: format!("use `{arg_text} !== -1` instead."),
                        start,
                        end,
                        edits: Vec::new(),
                    });
                }
            }
            UnaryOperator::UnaryPlus if opts.number && !opts.allow.contains("+") => {
                let target = unwrap_parens(&unary.argument);
                if !is_numeric_typed_expr(target) {
                    let arg_text = self.slice(target.span());
                    let (start, end) = self.map_span(unary.span);
                    self.out.push(Finding {
                        rule: RULE_NO_IMPLICIT_COERCION,
                        message: format!("use `Number({arg_text})` instead."),
                        start,
                        end,
                        edits: vec![Edit { start, end, text: format!("Number({arg_text})") }],
                    });
                }
            }
            UnaryOperator::UnaryNegation if opts.number && !opts.allow.contains("- -") => {
                if let Expression::UnaryExpression(inner) = unwrap_parens(&unary.argument)
                    && inner.operator == UnaryOperator::UnaryNegation
                {
                    let target = unwrap_parens(&inner.argument);
                    if !is_numeric_typed_expr(target) {
                        let arg_text = self.slice(target.span());
                        let (start, end) = self.map_span(unary.span);
                        self.out.push(Finding {
                            rule: RULE_NO_IMPLICIT_COERCION,
                            message: format!("use `Number({arg_text})` instead."),
                            start,
                            end,
                            edits: vec![Edit { start, end, text: format!("Number({arg_text})") }],
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn check_implicit_coercion_binary(
        &mut self,
        bin: &BinaryExpression<'_>,
        opts: &NoImplicitCoercionOptions,
    ) {
        if bin.operator == BinaryOperator::Multiplication
            && opts.number
            && !opts.allow.contains("*")
            && !self.in_division_left
        {
            let target = if is_number_one(&bin.left) && !is_numeric_typed_expr(&bin.right) {
                Some(&bin.right)
            } else if is_number_one(&bin.right) && !is_numeric_typed_expr(&bin.left) {
                Some(&bin.left)
            } else {
                None
            };
            if let Some(t) = target {
                let arg_text = self.slice(t.span());
                let (start, end) = self.map_span(bin.span);
                self.out.push(Finding {
                    rule: RULE_NO_IMPLICIT_COERCION,
                    message: format!("use `Number({arg_text})` instead."),
                    start,
                    end,
                    edits: vec![Edit { start, end, text: format!("Number({arg_text})") }],
                });
            }
        } else if bin.operator == BinaryOperator::Addition
            && opts.string
            && !opts.allow.contains("+")
        {
            let target = if is_empty_string_lit(&bin.left) && !is_string_typed_expr(&bin.right) {
                Some(&bin.right)
            } else if is_empty_string_lit(&bin.right) && !is_string_typed_expr(&bin.left) {
                Some(&bin.left)
            } else {
                None
            };
            if let Some(t) = target {
                let arg_text = self.slice(t.span());
                let (start, end) = self.map_span(bin.span);
                self.out.push(Finding {
                    rule: RULE_NO_IMPLICIT_COERCION,
                    message: format!("use `String({arg_text})` instead."),
                    start,
                    end,
                    edits: vec![Edit { start, end, text: format!("String({arg_text})") }],
                });
            }
        }
    }

    fn check_prefer_template_root(&mut self, bin: &BinaryExpression<'_>) {
        // Only run on the outermost `+` of a left-associative chain: skip if we already report via parent.
        let mut operands = Vec::new();
        flatten_addition(bin, &mut operands);
        let has_str = operands.iter().any(|e| is_string_lit_or_template(e));
        let has_non_lit = operands.iter().any(|e| !is_string_lit_or_template(e));
        if !has_str || !has_non_lit {
            return;
        }
        // Check if this is part of an outer `+`? In `walk_binary_expression`, we visit parent BEFORE child;
        // deduplicate by checking if an earlier `RULE_PREFER_TEMPLATE` finding already covers `bin.span`.
        let (start, end) = self.map_span(bin.span);
        if self
            .out
            .iter()
            .any(|f| f.rule == RULE_PREFER_TEMPLATE && f.start <= start && end <= f.end)
        {
            return;
        }

        let mut tpl = String::from("`");
        let mut can_fix = true;
        let mut prev_end: Option<u32> = None;
        for op in &operands {
            let op_span = op.span();
            let gap_ws = prev_end.map_or("", |pe| {
                let between = &self.src[pe as usize..op_span.start as usize];
                if let Some((before_plus, after_plus)) = between.split_once('+') {
                    if before_plus.chars().all(|c| c == ' ' || c == '\t')
                        && after_plus.chars().all(|c| c == ' ' || c == '\t')
                    {
                        // Preserve exact spaces around `+` just like ESLint's `prefer-template` fixer.
                        between
                    } else {
                        ""
                    }
                } else {
                    ""
                }
            });
            let extra_ws: String = gap_ws.chars().filter(|&c| c != '+').collect();
            match unwrap_parens(op) {
                Expression::StringLiteral(lit) => {
                    if let Some(s) = lit.value.as_str() {
                        for ch in s.chars() {
                            match ch {
                                '`' => tpl.push_str("\\`"),
                                '\\' => tpl.push_str("\\\\"),
                                _ => tpl.push(ch),
                            }
                        }
                    } else {
                        can_fix = false;
                    }
                }
                Expression::TemplateLiteral(inner) if inner.expressions.is_empty() => {
                    if let Some(q) = inner.quasis.first() {
                        tpl.push_str(q.value.raw.as_str());
                    }
                }
                other => {
                    tpl.push_str("${");
                    tpl.push_str(&extra_ws);
                    tpl.push_str(self.slice(other.span()));
                    tpl.push('}');
                }
            }
            prev_end = Some(op_span.end);
        }
        tpl.push('`');

        self.out.push(Finding {
            rule: RULE_PREFER_TEMPLATE,
            message: "Unexpected string concatenation.".to_string(),
            start,
            end,
            edits: if can_fix { vec![Edit { start, end, text: tpl }] } else { Vec::new() },
        });
    }

    fn check_object_shorthand(
        &mut self,
        obj: &ObjectExpression<'_>,
        opts: &ObjectShorthandOptions,
    ) {
        for prop in &obj.properties {
            match prop {
                ObjectPropertyKind::ObjectProperty(p) => {
                    let is_computed = p.key.is_computed();
                    let is_quoted = matches!(p.key, PropertyKey::StaticStringLiteral(_));
                    let key_name = match &p.key {
                        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                        PropertyKey::StaticStringLiteral(lit) if !opts.avoid_quotes => {
                            lit.value.as_str()
                        }
                        _ => None,
                    };

                    if p.shorthand {
                        if opts.mode == ObjectShorthandMode::Never {
                            let (start, end) = self.map_span(p.span);
                            if let Some(name) = key_name {
                                self.out.push(Finding {
                                    rule: RULE_OBJECT_SHORTHAND,
                                    message: "Expected longform property syntax.".to_string(),
                                    start,
                                    end,
                                    edits: vec![Edit {
                                        start,
                                        end,
                                        text: format!("{name}: {name}"),
                                    }],
                                });
                            }
                        }
                        continue;
                    }

                    // Check property shorthand `{ a: a }` -> `{ a }`
                    if matches!(
                        opts.mode,
                        ObjectShorthandMode::Always | ObjectShorthandMode::Properties
                    ) && !is_computed
                        && !is_quoted
                        && let Some(kname) = key_name
                        && let Expression::Identifier(val_id) = unwrap_parens(&p.value)
                        && val_id.name == kname
                    {
                        let (start, end) = self.map_span(p.span);
                        self.out.push(Finding {
                            rule: RULE_OBJECT_SHORTHAND,
                            message: "Expected property shorthand.".to_string(),
                            start,
                            end,
                            edits: vec![Edit { start, end, text: kname.to_string() }],
                        });
                        continue;
                    }

                    // Check method shorthand `{ a: function() {} }` -> `{ a() {} }`
                    if matches!(
                        opts.mode,
                        ObjectShorthandMode::Always | ObjectShorthandMode::Methods
                    ) && let Expression::FunctionExpression(func) = unwrap_parens(&p.value)
                        && func.id.is_none()
                    {
                        if let Some(kname) = key_name {
                            if opts.ignore_constructors
                                && kname.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                            {
                                continue;
                            }
                            if opts.methods_ignore_pattern.as_ref().is_some_and(|re| re.is_match(kname)) {
                                continue;
                            }
                        }
                        if opts.avoid_quotes && is_quoted {
                            continue;
                        }
                        let (start, end) = self.map_span(p.span);
                        let async_kw = if func.r#async { "async " } else { "" };
                        let star = if func.generator { "*" } else { "" };
                        let key_raw = self.slice(p.key.span());
                        let key_text = if is_computed { format!("[{key_raw}]") } else { key_raw.to_string() };
                        let params_text = self.slice(func.params.span);
                        let body_text = func.body.as_ref().map_or("{}", |b| self.slice(b.span));
                        self.out.push(Finding {
                            rule: RULE_OBJECT_SHORTHAND,
                            message: "Expected method shorthand.".to_string(),
                            start,
                            end,
                            edits: vec![Edit {
                                start,
                                end,
                                text: format!("{async_kw}{star}{key_text}{params_text} {body_text}"),
                            }],
                        });
                    }
                }
                ObjectPropertyKind::MethodProperty(m) => {
                    if opts.mode == ObjectShorthandMode::Never {
                        let (start, end) = self.map_span(m.span);
                        self.out.push(Finding {
                            rule: RULE_OBJECT_SHORTHAND,
                            message: "Expected longform method syntax.".to_string(),
                            start,
                            end,
                            edits: Vec::new(),
                        });
                    }
                }
                ObjectPropertyKind::SpreadProperty(_) => {}
            }
        }
    }

    fn check_quote_props_pattern(&mut self, pat: &ObjectPattern<'_>, opts: QuotePropsOptions) {
        let quote_char = match self.ctx.html_quote {
            Some('"') => '\'',
            _ => '"',
        };
        for prop in &pat.properties {
            if prop.shorthand || prop.key.is_computed() {
                continue;
            }
            match &prop.key {
                PropertyKey::StaticStringLiteral(lit) => {
                    if opts.mode == QuotePropsMode::AsNeeded
                        && opts.flags.unnecessary
                        && let Some(name) = lit.value.as_str()
                        && !prop_name_needs_quotes(name, opts.flags)
                    {
                        let (start, end) = self.map_span(lit.span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unnecessarily quoted property `{name}` found."),
                            start,
                            end,
                            edits: vec![Edit { start, end, text: name.to_string() }],
                        });
                    }
                }
                PropertyKey::StaticIdentifier(id) => {
                    let name = id.name.as_str();
                    if opts.mode == QuotePropsMode::Always {
                        let (start, end) = self.map_span(id.span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unquoted property `{name}` found."),
                            start,
                            end,
                            edits: vec![Edit {
                                start,
                                end,
                                text: format!("{quote_char}{name}{quote_char}"),
                            }],
                        });
                    } else if opts.mode == QuotePropsMode::AsNeeded
                        && opts.flags.keywords
                        && JS_KEYWORDS.contains(name)
                    {
                        let (start, end) = self.map_span(id.span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unquoted reserved word `{name}` used as key."),
                            start,
                            end,
                            edits: vec![Edit {
                                start,
                                end,
                                text: format!("{quote_char}{name}{quote_char}"),
                            }],
                        });
                    }
                }
                _ => {}
            }
        }
    }

    fn check_quote_props(&mut self, obj: &ObjectExpression<'_>, opts: QuotePropsOptions) {
        let quote_char = match self.ctx.html_quote {
            Some('"') => '\'',
            _ => '"',
        };

        let mut props_info: Vec<(oxc_span::Span, String, bool, bool)> = Vec::new();
        for prop in &obj.properties {
            let key = match prop {
                ObjectPropertyKind::ObjectProperty(p) if !p.shorthand => &p.key,
                ObjectPropertyKind::MethodProperty(m) => &m.key,
                _ => continue,
            };
            if key.is_computed() {
                continue;
            }
            match key {
                PropertyKey::StaticStringLiteral(lit) => {
                    if let Some(name) = lit.value.as_str() {
                        let needs_quotes = prop_name_needs_quotes(name, opts.flags);
                        props_info.push((lit.span, name.to_string(), true, needs_quotes));
                    }
                }
                PropertyKey::StaticIdentifier(id) => {
                    let name = id.name.as_str();
                    let needs_quotes = opts.flags.keywords && JS_KEYWORDS.contains(name);
                    props_info.push((id.span, name.to_string(), false, needs_quotes));
                }
                PropertyKey::StaticNumericLiteral(num) => {
                    let name = num.raw.as_ref().map_or_else(|| num.value.to_string(), |r| r.as_str().to_string());
                    let needs_quotes = opts.flags.numbers;
                    props_info.push((num.span, name, false, needs_quotes));
                }
                _ => {}
            }
        }

        match opts.mode {
            QuotePropsMode::Always => {
                for (span, name, is_quoted, _) in props_info {
                    if !is_quoted {
                        let (start, end) = self.map_span(span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unquoted property `{name}` found."),
                            start,
                            end,
                            edits: vec![Edit {
                                start,
                                end,
                                text: format!("{quote_char}{name}{quote_char}"),
                            }],
                        });
                    }
                }
            }
            QuotePropsMode::AsNeeded => {
                for (span, name, is_quoted, needs_quotes) in props_info {
                    if is_quoted && !needs_quotes && opts.flags.unnecessary {
                        let (start, end) = self.map_span(span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unnecessarily quoted property `{name}` found."),
                            start,
                            end,
                            edits: vec![Edit { start, end, text: name }],
                        });
                    } else if !is_quoted && needs_quotes {
                        let (start, end) = self.map_span(span);
                        self.out.push(Finding {
                            rule: RULE_QUOTE_PROPS,
                            message: format!("Unquoted reserved word `{name}` used as key."),
                            start,
                            end,
                            edits: vec![Edit {
                                start,
                                end,
                                text: format!("{quote_char}{name}{quote_char}"),
                            }],
                        });
                    }
                }
            }
            QuotePropsMode::Consistent => {
                let any_quoted = props_info.iter().any(|(_, _, q, _)| *q);
                let any_unquoted = props_info.iter().any(|(_, _, q, _)| !*q);
                if any_quoted && any_unquoted {
                    for (span, name, is_quoted, _) in props_info {
                        if !is_quoted {
                            let (start, end) = self.map_span(span);
                            self.out.push(Finding {
                                rule: RULE_QUOTE_PROPS,
                                message: "Inconsistently quoted property found.".to_string(),
                                start,
                                end,
                                edits: vec![Edit {
                                    start,
                                    end,
                                    text: format!("{quote_char}{name}{quote_char}"),
                                }],
                            });
                        }
                    }
                }
            }
            QuotePropsMode::ConsistentAsNeeded => {
                let any_needs = props_info.iter().any(|(_, _, _, needs)| *needs);
                if any_needs {
                    for (span, name, is_quoted, _) in props_info {
                        if !is_quoted {
                            let (start, end) = self.map_span(span);
                            self.out.push(Finding {
                                rule: RULE_QUOTE_PROPS,
                                message: "Inconsistently quoted property found.".to_string(),
                                start,
                                end,
                                edits: vec![Edit {
                                    start,
                                    end,
                                    text: format!("{quote_char}{name}{quote_char}"),
                                }],
                            });
                        }
                    }
                } else {
                    for (span, name, is_quoted, _) in props_info {
                        if is_quoted {
                            let (start, end) = self.map_span(span);
                            self.out.push(Finding {
                                rule: RULE_QUOTE_PROPS,
                                message: "Properties shouldn't be quoted as all quotes are redundant.".to_string(),
                                start,
                                end,
                                edits: vec![Edit { start, end, text: name }],
                            });
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn is_underscored_non_camel(name: &str) -> bool {
    let trimmed = name.trim_matches('_');
    if !trimmed.contains('_') {
        return false;
    }
    // `ALL_CAPS_CONST` is allowed by ESLint's `camelcase`.
    !trimmed.chars().all(|c| !c.is_alphabetic() || c.is_uppercase())
}

fn is_valid_dot_ident(name: &str, allow_keywords: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    if !allow_keywords && JS_KEYWORDS.contains(name) {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn prop_name_needs_quotes(name: &str, flags: QuotePropsFlags) -> bool {
    if name.is_empty() {
        return true;
    }
    if is_valid_dot_ident(name, !flags.keywords) {
        return false;
    }
    if !flags.numbers
        && name.bytes().all(|b| b.is_ascii_digit())
        && (name == "0" || !name.starts_with('0'))
    {
        return false;
    }
    true
}

fn is_typeof(expr: &Expression<'_>) -> bool {
    matches!(
        unwrap_parens(expr),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::Typeof
    )
}

fn literal_type_tag(expr: &Expression<'_>) -> Option<u8> {
    match unwrap_parens(expr) {
        Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => Some(1),
        Expression::NumericLiteral(_) => Some(2),
        Expression::BooleanLiteral(_) => Some(3),
        Expression::NullLiteral(_) => Some(4),
        Expression::BigIntLiteral(_) => Some(5),
        Expression::RegExpLiteral(_) => Some(6),
        _ => None,
    }
}

fn find_operator_span(src: &str, after_left: u32, before_right: u32, op: &str) -> oxc_span::Span {
    let start = (after_left as usize).min(src.len());
    let end = (before_right as usize).min(src.len());
    if start < end
        && let Some(rel) = src[start..end].find(op)
    {
        let s = u32::try_from(start + rel).unwrap_or(after_left);
        return oxc_span::Span::new(s, s + u32::try_from(op.len()).unwrap_or(0));
    }
    oxc_span::Span::new(after_left, before_right)
}

fn is_constant_condition_expr(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::ClassExpression(_)
        | Expression::ObjectExpression(_)
        | Expression::ArrayExpression(_) => true,
        Expression::TemplateLiteral(tpl) => {
            tpl.expressions.is_empty() || tpl.quasis.iter().any(|q| !q.value.raw.is_empty())
        }
        Expression::UnaryExpression(u) => {
            matches!(u.operator, UnaryOperator::Void) || is_constant_condition_expr(&u.argument)
        }
        Expression::BinaryExpression(b) => {
            !matches!(b.operator, BinaryOperator::In | BinaryOperator::Instanceof)
                && is_constant_condition_expr(&b.left)
                && is_constant_condition_expr(&b.right)
        }
        Expression::LogicalExpression(logical) => {
            let left = &logical.left;
            let right = &logical.right;
            let operator = logical.operator;
            let left_const = is_constant_condition_expr(left);
            let right_const = is_constant_condition_expr(right);
            if left_const && right_const {
                return true;
            }
            match operator {
                LogicalOperator::Or => {
                    (left_const && is_truthy_constant(left))
                        || (right_const && is_truthy_constant(right))
                }
                LogicalOperator::And => {
                    (left_const && !is_truthy_constant(left))
                        || (right_const && !is_truthy_constant(right))
                }
                LogicalOperator::Coalesce => false,
            }
        }
        Expression::SequenceExpression(seq) => {
            seq.expressions.last().is_some_and(is_constant_condition_expr)
        }
        _ => false,
    }
}

fn is_truthy_constant(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::BooleanLiteral(b) => b.value,
        Expression::NumericLiteral(n) => n.value != 0.0 && !n.value.is_nan(),
        Expression::StringLiteral(s) => s.value.as_str().is_some_and(|v| !v.is_empty()),
        Expression::ObjectExpression(_)
        | Expression::ArrayExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::RegExpLiteral(_) => true,
        _ => false,
    }
}

fn is_negated_expr(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::UnaryExpression(u) => u.operator == UnaryOperator::LogicalNot,
        Expression::BinaryExpression(b) => {
            matches!(b.operator, BinaryOperator::Inequality | BinaryOperator::StrictInequality)
        }
        _ => false,
    }
}

fn is_index_of_call(call: &CallExpression<'_>) -> bool {
    let Some(member) = call.callee.as_member_expression() else {
        return false;
    };
    match member {
        MemberExpression::StaticMemberExpression(s) => {
            matches!(s.property.name.as_str(), "indexOf" | "lastIndexOf")
        }
        _ => false,
    }
}

fn is_numeric_typed_expr(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::NumericLiteral(_) => true,
        Expression::CallExpression(c) => {
            matches!(&c.callee, Expression::Identifier(id) if id.name == "Number")
        }
        _ => false,
    }
}

fn is_string_typed_expr(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => true,
        Expression::CallExpression(c) => {
            matches!(&c.callee, Expression::Identifier(id) if id.name == "String")
        }
        _ => false,
    }
}

fn is_number_one(expr: &Expression<'_>) -> bool {
    matches!(unwrap_parens(expr), Expression::NumericLiteral(n) if (n.value - 1.0).abs() < f64::EPSILON)
}

fn is_empty_string_lit(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::StringLiteral(s) => s.value.as_str() == Some(""),
        Expression::TemplateLiteral(t) => {
            t.expressions.is_empty() && t.quasis.first().is_some_and(|q| q.value.raw.is_empty())
        }
        _ => false,
    }
}

fn is_string_lit_or_template(expr: &Expression<'_>) -> bool {
    matches!(unwrap_parens(expr), Expression::StringLiteral(_) | Expression::TemplateLiteral(_))
}

fn rightmost_add_string(expr: &Expression<'_>) -> Option<oxc_span::Span> {
    match unwrap_parens(expr) {
        Expression::StringLiteral(s) => Some(s.span),
        Expression::TemplateLiteral(t) => Some(t.span),
        Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
            rightmost_add_string(&b.right)
        }
        _ => None,
    }
}

fn leftmost_add_string(expr: &Expression<'_>) -> Option<oxc_span::Span> {
    match unwrap_parens(expr) {
        Expression::StringLiteral(s) => Some(s.span),
        Expression::TemplateLiteral(t) => Some(t.span),
        Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
            leftmost_add_string(&b.left)
        }
        _ => None,
    }
}

fn flatten_addition<'a>(bin: &'a BinaryExpression<'a>, out: &mut Vec<&'a Expression<'a>>) {
    if let Expression::BinaryExpression(left_bin) = unwrap_parens(&bin.left)
        && left_bin.operator == BinaryOperator::Addition
    {
        flatten_addition(left_bin, out);
    } else {
        out.push(&bin.left);
    }
    if let Expression::BinaryExpression(right_bin) = unwrap_parens(&bin.right)
        && right_bin.operator == BinaryOperator::Addition
    {
        flatten_addition(right_bin, out);
    } else {
        out.push(&bin.right);
    }
}

fn int_loses_f64_precision(n: u128) -> bool {
    n != 0 && (n >> n.trailing_zeros()) >= (1u128 << 53)
}

fn loses_precision(raw: &str, value: f64) -> bool {
    let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    if cleaned.starts_with("0x") || cleaned.starts_with("0X") {
        return u128::from_str_radix(&cleaned[2..], 16).map_or(true, int_loses_f64_precision);
    }
    if cleaned.starts_with("0b") || cleaned.starts_with("0B") {
        return u128::from_str_radix(&cleaned[2..], 2).map_or(true, int_loses_f64_precision);
    }
    if cleaned.starts_with("0o") || cleaned.starts_with("0O") {
        return u128::from_str_radix(&cleaned[2..], 8).map_or(true, int_loses_f64_precision);
    }
    if !cleaned.contains('.') && !cleaned.contains('e') && !cleaned.contains('E') {
        return cleaned.parse::<u128>().map_or(true, int_loses_f64_precision);
    }
    // Floating-point decimal precision loss check: compare significant digits.
    if !value.is_finite() {
        return true;
    }
    let sig_digits = cleaned
        .split(['e', 'E'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_digit)
        .skip_while(|&c| c == '0')
        .collect::<String>();
    let trimmed_sig = sig_digits.trim_end_matches('0');
    trimmed_sig.len() > 17
}

fn matches_restricted_selector(
    selector: &str,
    node_type: &str,
    detail: Option<&str>,
    is_mustache: bool,
    ancestor_call_callees: &[Option<String>],
) -> bool {
    let sel = selector.trim();
    if let Some(rest) = sel.strip_prefix("VElement > VExpressionContainer ") {
        return is_mustache
            && matches_restricted_selector(rest, node_type, detail, is_mustache, ancestor_call_callees);
    }
    if let Some((anc, child)) = sel.split_once(' ')
        && !anc.is_empty()
        && !child.starts_with('>')
        && anc.starts_with("CallExpression")
    {
        let anc_matches = if anc == "CallExpression" {
            !ancestor_call_callees.is_empty()
        } else {
            let expected_name = extract_selector_attr(anc, "callee.name");
            let expects_ident = extract_selector_attr(anc, "callee.type") == Some("Identifier");
            ancestor_call_callees.iter().any(|c| {
                if let Some(name) = c {
                    expected_name.is_none_or(|e| e == name)
                } else {
                    !expects_ident && expected_name.is_none()
                }
            })
        };
        return anc_matches
            && matches_restricted_selector(child, node_type, detail, is_mustache, ancestor_call_callees);
    }
    if sel == node_type {
        return true;
    }
    if let Some(rest) = sel.strip_prefix(node_type)
        && let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        && let Some((attr, val_raw)) = inner.split_once('=')
        && let Some(actual) = detail
    {
        let val = val_raw
            .trim()
            .trim_matches('\'')
            .trim_matches('"');
        if matches!(attr.trim(), "name" | "operator" | "callee.name" | "property.name") {
            return actual == val;
        }
    }
    false
}

fn extract_selector_attr<'a>(sel: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("[{key}=");
    let start = sel.find(&needle)? + needle.len();
    let end = sel[start..].find(']')?;
    Some(sel[start..start + end].trim().trim_matches('\'').trim_matches('"'))
}

fn parse_call_nth_child_selector(selector: &str) -> Option<(usize, &str)> {
    let rest = selector.trim().strip_prefix("CallExpression > :nth-child(")?;
    let (n_str, after) = rest.split_once(')')?;
    let n = n_str.trim().parse::<usize>().ok()?;
    let cond = after.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (attr, val) = cond.split_once("!=")?;
    if attr.trim() != "value" {
        return None;
    }
    Some((n, val.trim().trim_matches('\'').trim_matches('"')))
}

fn parse_single_object<T: Default + for<'de> Deserialize<'de>>(raw: &[Value]) -> Result<T, String> {
    if raw.is_empty() {
        return Ok(T::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
}
