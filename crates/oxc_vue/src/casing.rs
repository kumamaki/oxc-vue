//! String casing helpers mirroring `eslint-plugin-vue`'s `lib/utils/casing.ts`.

use cow_utils::CowUtils;

/// Capitalize the first Unicode scalar value.
pub fn capitalize(str: &str) -> String {
    let mut chars = str.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(str.len());
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
}

/// Whether `str` contains ASCII symbol characters disallowed in standard case formats.
pub fn has_symbols(str: &str) -> bool {
    str.bytes().any(|b| {
        matches!(
            b,
            b'!' | b'"'
                | b'#'
                | b'%'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b'.'
                | b'/'
                | b':'
                | b';'
                | b'<'
                | b'='
                | b'>'
                | b'?'
                | b'@'
                | b'['
                | b'\\'
                | b']'
                | b'^'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
        )
    })
}

/// Whether `str` contains any ASCII uppercase letter (`A`–`Z`).
pub fn has_upper(str: &str) -> bool {
    str.bytes().any(|b| b.is_ascii_uppercase())
}

/// Convert text to `kebab-case` (mirrors `str.replaceAll("_", "-").replaceAll(/\B([A-Z])/gu, "-$1").toLowerCase()`).
pub fn kebab_case(str: &str) -> String {
    let replaced = str.cow_replace('_', "-");
    let chars: Vec<char> = replaced.chars().collect();
    let mut out = String::with_capacity(replaced.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        // `\B` before an ASCII uppercase letter holds iff the previous char is a JS word char (`[A-Za-z0-9_]`).
        if ch.is_ascii_uppercase() && idx > 0 && is_js_word_char(chars[idx - 1]) {
            out.push('-');
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

/// Whether `str` is in `kebab-case`.
pub fn is_kebab_case(str: &str) -> bool {
    !has_upper(str)
        && !has_symbols(str)
        && !str.starts_with('-')
        && !str.contains('_')
        && !str.contains("--")
        && !str.chars().any(char::is_whitespace)
}

/// Convert text to `snake_case`.
pub fn snake_case(str: &str) -> String {
    let chars: Vec<char> = str.chars().collect();
    let mut out = String::with_capacity(str.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '-' {
            out.push('_');
            continue;
        }
        if ch.is_ascii_uppercase() && idx > 0 && is_js_word_char(chars[idx - 1]) {
            out.push('_');
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

/// Whether `str` is in `snake_case`.
pub fn is_snake_case(str: &str) -> bool {
    !has_upper(str)
        && !has_symbols(str)
        && !str.contains('-')
        && !str.contains("__")
        && !str.chars().any(char::is_whitespace)
}

/// Whether `str` is in `PascalCase`.
pub fn is_pascal_case(str: &str) -> bool {
    !has_symbols(str)
        && !str.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && !str.contains('-')
        && !str.contains('_')
        && !str.chars().any(char::is_whitespace)
}

/// Whether `str` is in `camelCase`.
pub fn is_camel_case(str: &str) -> bool {
    !has_symbols(str)
        && !str.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && !str.contains('-')
        && !str.contains('_')
        && !str.chars().any(char::is_whitespace)
}

/// Convert text to `camelCase`.
pub fn camel_case(str: &str) -> String {
    if is_pascal_case(str) {
        let mut chars = str.chars();
        let Some(first) = chars.next() else {
            return String::new();
        };
        let mut out = String::with_capacity(str.len());
        for lower in first.to_lowercase() {
            out.push(lower);
        }
        out.push_str(chars.as_str());
        return out;
    }

    let mut out = String::with_capacity(str.len());
    let mut chars = str.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, '-' | '_')
            && let Some(&next) = chars.peek()
            && is_js_word_char(next)
        {
            chars.next();
            for upper in next.to_uppercase() {
                out.push(upper);
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// Convert text to `PascalCase`.
pub fn pascal_case(str: &str) -> String {
    capitalize(&camel_case(str))
}

const fn is_js_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}
