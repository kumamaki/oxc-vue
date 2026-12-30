//! Template `<!-- eslint-disable ... -->` suppression comment handling.

use rustc_hash::FxHashSet;

use crate::Finding;

/// Parsed template disable-comment directives for one SFC.
pub struct SuppressionMap {
    line_starts: Vec<u32>,
    disabled_all_lines: FxHashSet<usize>,
    disabled_rule_lines: Vec<(usize, String)>,
}

impl SuppressionMap {
    /// Scan HTML comments in `source` for ESLint/Oxlint disable directives.
    /// Returns `None` when the file contains no disable directive comments at all.
    pub fn parse(source: &str) -> Option<Self> {
        if !source.contains("eslint-disable")
            && !source.contains("oxlint-disable")
            && !source.contains("eslint-enable")
            && !source.contains("oxlint-enable")
        {
            return None;
        }

        let mut line_starts = vec![0u32];
        for idx in memchr::memchr_iter(b'\n', source.as_bytes()) {
            if let Ok(next) = u32::try_from(idx + 1) {
                line_starts.push(next);
            }
        }
        let total_lines = line_starts.len();

        let mut disabled_all_lines = FxHashSet::default();
        let mut disabled_rule_lines = Vec::new();
        let mut block_all = false;
        let mut block_rules: FxHashSet<String> = FxHashSet::default();
        let mut block_cursor_line = 0usize;

        let bytes = source.as_bytes();
        let mut i = 0usize;
        while i + 7 <= bytes.len() {
            if !bytes[i..].starts_with(b"<!--") {
                i += 1;
                continue;
            }
            let Some(end_rel) = bytes[i + 4..].windows(3).position(|w| w == b"-->") else {
                break;
            };
            let comment_start = i;
            let comment_end = i + 4 + end_rel + 3;
            let body = source[i + 4..i + 4 + end_rel].trim();
            let comment_line =
                offset_to_line(&line_starts, u32::try_from(comment_start).unwrap_or(u32::MAX));
            let comment_end_line = offset_to_line(
                &line_starts,
                u32::try_from(comment_end.saturating_sub(1)).unwrap_or(u32::MAX),
            );

            // Flush any active block disables up to this comment line.
            flush_block_range(
                block_cursor_line,
                comment_line,
                block_all,
                &block_rules,
                &mut disabled_all_lines,
                &mut disabled_rule_lines,
            );
            block_cursor_line = comment_line;

            if let Some((kind, rules)) = parse_directive(body) {
                match kind {
                    DirectiveKind::DisableNextLine => {
                        let target = comment_end_line + 1;
                        if rules.is_empty() {
                            disabled_all_lines.insert(target);
                        } else {
                            for rule in rules {
                                disabled_rule_lines.push((target, rule));
                            }
                        }
                    }
                    DirectiveKind::DisableLine => {
                        for line in comment_line..=comment_end_line {
                            if rules.is_empty() {
                                disabled_all_lines.insert(line);
                            } else {
                                for rule in &rules {
                                    disabled_rule_lines.push((line, rule.clone()));
                                }
                            }
                        }
                    }
                    DirectiveKind::DisableBlock => {
                        if rules.is_empty() {
                            block_all = true;
                        } else {
                            for rule in rules {
                                block_rules.insert(rule);
                            }
                        }
                    }
                    DirectiveKind::EnableBlock => {
                        if rules.is_empty() {
                            block_all = false;
                            block_rules.clear();
                        } else {
                            for rule in rules {
                                block_rules.remove(&rule);
                            }
                        }
                    }
                }
            }

            i = comment_end;
        }

        flush_block_range(
            block_cursor_line,
            total_lines,
            block_all,
            &block_rules,
            &mut disabled_all_lines,
            &mut disabled_rule_lines,
        );

        Some(Self { line_starts, disabled_all_lines, disabled_rule_lines })
    }

    /// Filter out findings suppressed by template disable comments.
    pub fn retain(&self, findings: &mut Vec<Finding>) {
        findings.retain(|finding| !self.is_suppressed(finding.rule, finding.start));
    }

    fn is_suppressed(&self, rule_name: &str, offset: u32) -> bool {
        let line = offset_to_line(&self.line_starts, offset);
        if self.disabled_all_lines.contains(&line) {
            return true;
        }
        let bare = rule_name.strip_prefix("vue/").unwrap_or(rule_name);
        self.disabled_rule_lines.iter().any(|(disabled_line, disabled_rule)| {
            *disabled_line == line
                && (disabled_rule == rule_name
                    || disabled_rule == bare
                    || disabled_rule.strip_prefix("vue/") == Some(bare))
        })
    }
}

enum DirectiveKind {
    DisableNextLine,
    DisableLine,
    DisableBlock,
    EnableBlock,
}

fn parse_directive(body: &str) -> Option<(DirectiveKind, Vec<String>)> {
    let prefixes = [
        ("eslint-disable-next-line", DirectiveKind::DisableNextLine),
        ("oxlint-disable-next-line", DirectiveKind::DisableNextLine),
        ("eslint-disable-line", DirectiveKind::DisableLine),
        ("oxlint-disable-line", DirectiveKind::DisableLine),
        ("eslint-disable", DirectiveKind::DisableBlock),
        ("oxlint-disable", DirectiveKind::DisableBlock),
        ("eslint-enable", DirectiveKind::EnableBlock),
        ("oxlint-enable", DirectiveKind::EnableBlock),
    ];
    for (prefix, kind) in prefixes {
        if let Some(rest) = body.strip_prefix(prefix) {
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                continue;
            }
            // Strip `-- explanation` trailer.
            let rule_part = rest.split("--").next().unwrap_or(rest);
            let rules = rule_part
                .split([',', ' ', '\t', '\n', '\r'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            return Some((kind, rules));
        }
    }
    None
}

fn flush_block_range(
    from: usize,
    to: usize,
    block_all: bool,
    block_rules: &FxHashSet<String>,
    disabled_all_lines: &mut FxHashSet<usize>,
    disabled_rule_lines: &mut Vec<(usize, String)>,
) {
    if !block_all && block_rules.is_empty() {
        return;
    }
    for line in from..to {
        if block_all {
            disabled_all_lines.insert(line);
        }
        for rule in block_rules {
            disabled_rule_lines.push((line, rule.clone()));
        }
    }
}

fn offset_to_line(line_starts: &[u32], offset: u32) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(idx) => idx,
        Err(idx) => idx.saturating_sub(1),
    }
}
