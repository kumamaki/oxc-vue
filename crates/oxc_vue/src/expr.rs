//! Vue template expression parsing backed directly by workspace `oxc_parser`.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, BindingPattern, CatchClause, ChainElement, Expression,
    FormalParameter, Function, IdentifierReference, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::{ParseOptions, ParserReturn, Source};
use oxc_span::{GetSpan, SourceType};
use rustc_hash::FxHashSet;

/// Returned when a Vue template snippet does not parse cleanly as a single JS/TS expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseExpressionError;

/// Parse a template expression (`{{ expr }}`, `:prop="expr"`, `v-if="expr"`) as TypeScript,
/// returning `Ok(expr)` only when the entire trimmed input parses cleanly as a single expression.
///
/// # Errors
///
/// Returns `Err(ParseExpressionError)` when parsing fails or trailing non-comment tokens remain.
pub fn parse_expression<'a>(
    allocator: &'a Allocator,
    source: &'a str,
) -> Result<Expression<'a>, ParseExpressionError> {
    let trimmed = source.trim();
    if let Ok(expr) = Source::from_str(trimmed, SourceType::ts(), allocator).parse_expression()
        && is_empty_js(&trimmed[expr.span().end as usize..])
    {
        return Ok(expr);
    }
    Err(ParseExpressionError)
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
    for ident in pattern.get_binding_identifiers() {
        out.push(ident.name.to_string());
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

/// Extract all bound identifier names from a `v-slot` parameter list (`{ foo, bar: baz }`, `slotProps`).
pub fn extract_slot_binding_names(params: &str, out: &mut Vec<String>) {
    let trimmed = params.trim();
    if trimmed.is_empty() {
        return;
    }
    let wrapped = format!("function _({trimmed}) {{}}");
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

/// Collect all free (non-locally-shadowed) identifier names referenced inside `expression`.
pub fn collect_referenced_identifiers(expression: &Expression<'_>) -> FxHashSet<String> {
    struct RefCollector {
        scopes: Vec<FxHashSet<String>>,
        out: FxHashSet<String>,
    }

    impl RefCollector {
        fn is_shadowed(&self, name: &str) -> bool {
            self.scopes.iter().any(|scope| scope.contains(name))
        }
    }

    impl<'a> Visit<'a> for RefCollector {
        fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
            let name = ident.name.as_str();
            if !self.is_shadowed(name) {
                self.out.insert(name.to_string());
            }
        }

        fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
            let mut scope = FxHashSet::default();
            let mut names = Vec::new();
            for param in &arrow.params.items {
                collect_binding_pattern_names(&param.pattern, &mut names);
            }
            if let Some(rest) = &arrow.params.rest {
                collect_binding_pattern_names(&rest.rest.argument, &mut names);
            }
            scope.extend(names);
            self.scopes.push(scope);
            walk::walk_arrow_function_expression(self, arrow);
            self.scopes.pop();
        }

        fn visit_function(&mut self, func: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let mut scope = FxHashSet::default();
            if let Some(id) = &func.id {
                scope.insert(id.name.as_str().to_string());
            }
            let mut names = Vec::new();
            for param in &func.params.items {
                collect_binding_pattern_names(&param.pattern, &mut names);
            }
            if let Some(rest) = &func.params.rest {
                collect_binding_pattern_names(&rest.rest.argument, &mut names);
            }
            scope.extend(names);
            self.scopes.push(scope);
            walk::walk_function(self, func, flags);
            self.scopes.pop();
        }

        fn visit_catch_clause(&mut self, catch: &CatchClause<'a>) {
            let mut scope = FxHashSet::default();
            if let Some(param) = &catch.param {
                let mut names = Vec::new();
                collect_binding_pattern_names(&param.pattern, &mut names);
                scope.extend(names);
            }
            self.scopes.push(scope);
            walk::walk_catch_clause(self, catch);
            self.scopes.pop();
        }

        fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
            if let Some(scope) = self.scopes.last_mut() {
                let mut names = Vec::new();
                collect_binding_pattern_names(&decl.id, &mut names);
                scope.extend(names);
            }
            walk::walk_variable_declarator(self, decl);
        }
    }

    let mut collector = RefCollector { scopes: Vec::new(), out: FxHashSet::default() };
    collector.visit_expression(expression);
    collector.out
}

/// Collect referenced identifiers by parsing `source` as a template expression.
pub fn collect_expression_references(source: &str) -> FxHashSet<String> {
    let allocator = Allocator::default();
    parse_expression(&allocator, source)
        .map_or_else(|_| FxHashSet::default(), |expr| collect_referenced_identifiers(&expr))
}

/// Tokenize a JS snippet into non-whitespace, non-comment token slices for `equalTokens` checks.
pub fn js_tokens(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        // String literal ('...' or "...")
        if b == b'\'' || b == b'"' {
            let start = i;
            let quote = b;
            i += 1;
            while i < len && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < len {
                i += 1;
            }
            tokens.push(&source[start..i]);
            continue;
        }
        // Identifier or keyword
        if is_ident_byte(b) && !b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && is_ident_byte(bytes[i]) {
                i += 1;
            }
            tokens.push(&source[start..i]);
            continue;
        }
        // Number literal
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            tokens.push(&source[start..i]);
            continue;
        }
        // Multi-character JS punctuators
        let start = i;
        let rem = &source[i..];
        let step = if rem.starts_with(">>>=") {
            4
        } else if rem.starts_with("===")
            || rem.starts_with("!==")
            || rem.starts_with("...")
            || rem.starts_with(">>>")
            || rem.starts_with("<<=")
            || rem.starts_with(">>=")
            || rem.starts_with("**=")
            || rem.starts_with("&&=")
            || rem.starts_with("||=")
            || rem.starts_with("??=")
        {
            3
        } else if rem.starts_with("==")
            || rem.starts_with("!=")
            || rem.starts_with("<=")
            || rem.starts_with(">=")
            || rem.starts_with("&&")
            || rem.starts_with("||")
            || rem.starts_with("??")
            || rem.starts_with("?.")
            || rem.starts_with("=>")
            || rem.starts_with("++")
            || rem.starts_with("--")
            || rem.starts_with("**")
            || rem.starts_with("<<")
            || rem.starts_with(">>")
            || rem.starts_with("+=")
            || rem.starts_with("-=")
            || rem.starts_with("*=")
            || rem.starts_with("/=")
            || rem.starts_with("%=")
            || rem.starts_with("&=")
            || rem.starts_with("|=")
            || rem.starts_with("^=")
        {
            2
        } else {
            source[i..].chars().next().map_or(1, char::len_utf8)
        };
        i += step;
        tokens.push(&source[start..i]);
    }
    tokens
}

/// Whether two JS expression snippets have identical token sequences (ignoring whitespace/comments).
pub fn js_tokens_equal(a: &str, b: &str) -> bool {
    js_tokens(a) == js_tokens(b)
}

/// Whether `source` contains no JS tokens (empty, whitespace-only, or comment-only).
pub fn is_empty_js(source: &str) -> bool {
    js_tokens(source).is_empty()
}

/// Unwrap enclosing parentheses only.
pub fn unwrap_parens<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    expression.without_parentheses()
}

/// Unwrap enclosing parentheses and TypeScript type assertions (`!`, `as`, `satisfies`, `<T>`).
pub fn unwrap_parens_and_ts<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    expression.get_inner_expression()
}

/// Extract a static string value from a string literal or no-substitution template literal.
pub fn string_literal_value<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    match expr.without_parentheses() {
        Expression::StringLiteral(s) => s.value.as_str(),
        Expression::TemplateLiteral(t) => t.single_quasi()?.as_str(),
        _ => None,
    }
}

/// Split `input` on top-level commas, respecting balanced `()[]{}`, quotes, and escapes.
pub fn split_top_level_commas(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' | b'`' => quote = Some(b),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= input.len() {
        parts.push(input[start..].trim());
    }
    parts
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
        unwrap_parens(expression),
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
            if l.eq_ignore_ascii_case("ts")
                || l.eq_ignore_ascii_case("mts")
                || l.eq_ignore_ascii_case("cts") =>
        {
            SourceType::ts()
        }
        _ => SourceType::mjs(),
    }
}

/// Map a standalone JS/TS module filename to an OXC [`SourceType`].
pub fn module_source_type(filename: &str) -> SourceType {
    SourceType::from_path(filename).unwrap_or_else(|_| SourceType::mjs())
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
