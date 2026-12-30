//! Pattern matching helper mirroring `eslint-plugin-vue`'s `toRegExpGroupMatcher`.
//!
//! Each entry is either a `/pattern/flags` regex literal string or an exact string match.

use lazy_regex::regex::{Regex, RegexBuilder};

/// Compiled matcher for an optional list of exact strings or `/regex/flags` patterns.
#[derive(Debug, Default, Clone)]
pub struct PatternMatcher {
    patterns: Vec<CompiledPattern>,
}

#[derive(Debug, Clone)]
enum CompiledPattern {
    Exact(String),
    Regex(Regex),
}

impl PatternMatcher {
    /// Compile a list of raw ESLint pattern strings.
    ///
    /// # Errors
    ///
    /// Returns an error if a `/pattern/flags` string fails regex compilation.
    pub fn compile(raw: &[String]) -> Result<Self, String> {
        let mut patterns = Vec::with_capacity(raw.len());
        for entry in raw {
            patterns.push(compile_one(entry)?);
        }
        Ok(Self { patterns })
    }

    /// Returns `true` when `value` matches any pattern in the group.
    pub fn is_match(&self, value: &str) -> bool {
        self.patterns.iter().any(|pattern| match pattern {
            CompiledPattern::Exact(exact) => exact == value,
            CompiledPattern::Regex(regex) => regex.is_match(value),
        })
    }
}

fn compile_one(raw: &str) -> Result<CompiledPattern, String> {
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
                other => {
                    return Err(format!("Unsupported regex flag '{other}' in pattern \"{raw}\"."));
                }
            }
        }
        let regex =
            builder.build().map_err(|error| format!("Invalid regex pattern \"{raw}\": {error}"))?;
        return Ok(CompiledPattern::Regex(regex));
    }
    Ok(CompiledPattern::Exact(raw.to_string()))
}
