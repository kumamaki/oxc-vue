//! Vue template expression parsing backed directly by workspace `oxc_parser`.

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, ChainElement, Expression, FormalParameter};
use oxc_parser::{ParseOptions, ParserReturn, Source};
use oxc_span::{GetSpan, SourceType};

/// Parse a template expression (`{{ expr }}`, `:prop="expr"`, `v-if="expr"`) as TypeScript,
/// returning `Ok(expr)` only when the entire trimmed input parses cleanly as a single expression.
///
/// # Errors
///
/// Returns `Err(offset)` with the first syntax error's relative byte offset when parsing fails.
pub fn parse_expression<'a>(
    allocator: &'a Allocator,
    source: &'a str,
) -> Result<Expression<'a>, Option<u32>> {
    let trimmed = source.trim();
    if let Ok(expr) = Source::from_str(trimmed, SourceType::ts(), allocator).parse_expression()
        && expr.span().end as usize == trimmed.len()
    {
        return Ok(expr);
    }
    let wrapped = format!("({source}\n);");
    let err_alloc = Allocator::default();
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &err_alloc).parse();
    Err(first_diagnostic_offset(&parsed, 1))
}

/// Validate a template expression (expression mode, or statement mode for `v-on` handlers),
/// returning `Some(relative_byte_offset)` on a syntax error.
pub fn expression_syntax_error_offset(source: &str, is_event_handler: bool) -> Option<u32> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return None;
    }
    let allocator = Allocator::default();
    let wrapped = format!("({source}\n);");
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if parsed.diagnostics.is_empty() {
        return None;
    }
    if is_event_handler && is_valid_statement_list(source, &allocator) {
        return None;
    }
    // Vue rewrites bare simple identifiers (including reserved words like `class`)
    // to `_ctx.<name>` before parsing JS.
    if is_vue_simple_identifier(trimmed) {
        return None;
    }
    first_diagnostic_offset(&parsed, 1).or(Some(0))
}

/// Whether `source` parses as a JS expression or `v-on` statement without Vue's `_ctx` fallback.
///
/// Used by `vue/valid-v-on` to flag bare JS keywords like `@click="const"` or `@click="delete"`.
pub fn parses_as_v_on_handler_strict(source: &str) -> bool {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return true;
    }
    let allocator = Allocator::default();
    let wrapped = format!("({source}\n);");
    if Source::from_str(&wrapped, SourceType::ts(), &allocator).parse().diagnostics.is_empty() {
        return true;
    }
    is_valid_statement_list(source, &allocator)
}

fn is_valid_statement_list(source: &str, allocator: &Allocator) -> bool {
    Source::from_str(source, SourceType::ts(), allocator)
        .parse_with_options(ParseOptions {
            allow_return_outside_function: true,
            ..ParseOptions::default()
        })
        .diagnostics
        .is_empty()
}

/// Validate a `v-for` directive value (`lhs in/of rhs`), returning `Some(relative_byte_offset)`
/// on a syntax error.
pub fn v_for_syntax_error_offset(content: &str) -> Option<u32> {
    if content.is_empty() {
        return None;
    }
    let Some((lhs, rhs)) = split_v_for_raw(content) else {
        return Some(0);
    };
    let lhs_trimmed = lhs.trim();
    let rhs_trimmed = rhs.trim();
    if lhs_trimmed.is_empty() || rhs_trimmed.is_empty() {
        return Some(0);
    }
    let allocator = Allocator::default();
    let (params, params_offset) =
        match lhs_trimmed.strip_prefix('(').and_then(|inner| inner.strip_suffix(')')) {
            Some(inner) => (inner, subslice_offset(content, inner)),
            None => (lhs_trimmed, subslice_offset(content, lhs_trimmed)),
        };
    let lhs_wrapped = format!("function _({params}) {{}}");
    let lhs_parsed = Source::from_str(&lhs_wrapped, SourceType::ts(), &allocator).parse();
    if !lhs_parsed.diagnostics.is_empty() {
        let rel = first_diagnostic_offset(&lhs_parsed, 11).unwrap_or(0);
        return Some(params_offset + rel);
    }
    let rhs_offset = subslice_offset(content, rhs_trimmed);
    let rhs_wrapped = format!("({rhs_trimmed}\n);");
    let rhs_parsed = Source::from_str(&rhs_wrapped, SourceType::ts(), &allocator).parse();
    if !rhs_parsed.diagnostics.is_empty() {
        if is_vue_simple_identifier(rhs_trimmed) {
            return None;
        }
        let rel = first_diagnostic_offset(&rhs_parsed, 1).unwrap_or(0);
        return Some(rhs_offset + rel);
    }
    None
}

/// Extract all bound identifier names from a `v-for` LHS (`x`, `(x, i)`, `{ a, b: c }`).
pub fn extract_v_for_binding_names(aliases: &str, out: &mut Vec<String>) {
    let trimmed = aliases.trim();
    if trimmed.is_empty() {
        return;
    }
    let inner = trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')).unwrap_or(trimmed);
    let wrapped = format!("function _({inner}) {{}}");
    let allocator = Allocator::default();
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    if let Some(oxc_ast::ast::Statement::FunctionDeclaration(func)) = parsed.program.body.first() {
        for FormalParameter { pattern, .. } in &func.params.items {
            collect_binding_pattern_names(pattern, out);
        }
    }
}

fn collect_binding_pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => out.push(id.name.to_string()),
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collect_binding_pattern_names(&prop.value, out);
            }
            if let Some(rest) = &obj.rest {
                collect_binding_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for elem in &arr.elements {
                if let Some(binding) = elem.as_binding_pattern() {
                    collect_binding_pattern_names(binding, out);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_binding_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assign) => {
            collect_binding_pattern_names(&assign.left, out);
        }
    }
}

/// Split a `v-for` expression on its top-level ` in ` / ` of ` delimiter.
pub fn split_v_for_raw(content: &str) -> Option<(&str, &str)> {
    let (start, end, _) = find_v_for_delimiter(content)?;
    Some((&content[..start], &content[end..]))
}

/// Locate the top-level `in` or `of` delimiter token in a `v-for` expression.
pub fn find_v_for_delimiter(content: &str) -> Option<(usize, usize, &'static str)> {
    let bytes = content.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    let mut seen_lhs = false;

    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                seen_lhs = true;
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'(' | b'[' | b'{' => {
                seen_lhs = true;
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b if b.is_ascii_whitespace() => {
                i += 1;
            }
            _ if depth == 0 && seen_lhs => {
                let delim = match bytes.get(i..i + 2) {
                    Some(b"in") => Some("in"),
                    Some(b"of") => Some("of"),
                    _ => None,
                };
                if let Some(delim) = delim {
                    let prev_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
                    let next_ok = i + 2 == bytes.len() || !is_ident_byte(bytes[i + 2]);
                    if prev_ok && next_ok {
                        return Some((i, i + 2, delim));
                    }
                }
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            _ => {
                seen_lhs = true;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                if i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b'[' | b'{' | b')' | b']' | b'}')
                {
                    i += 1;
                }
            }
        }
    }
    None
}

/// Unwrap enclosing parentheses and TypeScript type assertions (`!`, `as`, `satisfies`, `<T>`).
pub fn unwrap_parens_and_ts<'a>(mut expression: &'a Expression<'a>) -> &'a Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(paren) => &paren.expression,
            Expression::TSNonNullExpression(non_null) => &non_null.expression,
            Expression::TSAsExpression(ts_as) => &ts_as.expression,
            Expression::TSSatisfiesExpression(sat) => &sat.expression,
            Expression::TSTypeAssertion(assert) => &assert.expression,
            _ => return expression,
        };
    }
}

/// Whether `expression` is a valid left-hand side target for `v-model` or `:prop.sync`.
pub fn is_assignable_lhs(expression: &Expression<'_>) -> bool {
    matches!(
        unwrap_parens_and_ts(expression),
        Expression::Identifier(_)
            | Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_)
    )
}

/// Whether `expression` is an optional-chaining member access (`a?.b`, `a?.[b]`).
pub fn is_optional_chain_member(expression: &Expression<'_>) -> bool {
    matches!(
        expression,
        Expression::ChainExpression(chain)
            if matches!(
                &chain.expression,
                ChainElement::StaticMemberExpression(_)
                    | ChainElement::ComputedMemberExpression(_)
                    | ChainElement::PrivateFieldExpression(_)
            )
    )
}

/// Whether `expression` is a member access whose base object is optional-chained or `null`
/// (e.g. `(a?.b).c` or `(null).a`).
pub fn is_maybe_null_object_member(expression: &Expression<'_>) -> bool {
    let mut current = unwrap_parens_and_ts(expression);
    loop {
        while let Expression::ParenthesizedExpression(paren) = current {
            current = &paren.expression;
        }
        current = match current {
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::ComputedMemberExpression(member) => &member.object,
            Expression::PrivateFieldExpression(member) => &member.object,
            _ => return false,
        };
        while let Expression::ParenthesizedExpression(paren) = current {
            current = &paren.expression;
        }
        if matches!(current, Expression::ChainExpression(_) | Expression::NullLiteral(_)) {
            return true;
        }
    }
}

/// Return the identifier name if `expression` (unwrapping parens/TS assertions) is a bare identifier.
pub fn unwrapped_identifier_name<'a>(expression: &'a Expression<'a>) -> Option<&'a str> {
    match unwrap_parens_and_ts(expression) {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Map a `<script lang="...">` attribute to an OXC [`SourceType`].
pub fn script_source_type(lang: Option<&str>) -> SourceType {
    match lang {
        Some(l) if l.eq_ignore_ascii_case("tsx") => SourceType::tsx(),
        Some(l) if l.eq_ignore_ascii_case("jsx") => SourceType::jsx(),
        Some(l)
            if l.eq_ignore_ascii_case("js")
                || l.eq_ignore_ascii_case("mjs")
                || l.eq_ignore_ascii_case("cjs") =>
        {
            SourceType::mjs()
        }
        _ => SourceType::ts(),
    }
}

/// Extract the byte offset of the primary diagnostic label relative to a wrapper prefix.
pub fn first_diagnostic_offset(parsed: &ParserReturn<'_>, prefix_len: u32) -> Option<u32> {
    let diag = parsed.diagnostics.first()?;
    let label = diag.labels.iter().find(|label| label.primary()).or_else(|| diag.labels.first())?;
    Some(label.offset().saturating_sub(prefix_len))
}

fn is_vue_simple_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| !c.is_ascii_digit() && is_vue_ident_char(c))
        && chars.all(is_vue_ident_char)
}

fn is_vue_ident_char(ch: char) -> bool {
    ch == '$' || ch == '_' || ch.is_ascii_alphanumeric() || ch >= '\u{A0}'
}

fn subslice_offset(outer: &str, inner: &str) -> u32 {
    let delta = (inner.as_ptr() as usize).saturating_sub(outer.as_ptr() as usize);
    u32::try_from(delta).unwrap_or(0)
}
