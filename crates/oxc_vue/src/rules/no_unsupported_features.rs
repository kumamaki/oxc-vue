//! Native `vue/no-unsupported-features` rule with built-in semver range subset checking.

use oxc_ast::ast::{CallExpression, Expression, Program};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{AttributeKind, Element, NodeId, NodeKind, Quote, Root},
};
use phf::{Set, phf_set};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    expr::unwrap_parens,
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
};

pub const RULE_NAME: &str = "vue/no-unsupported-features";

static VALID_SYNTAX_NAMES: Set<&'static str> = phf_set! {
    "style-css-vars-injection",
    "is-attribute-with-vue-prefix",
    "v-memo",
    "v-bind-prop-modifier-shorthand",
    "v-bind-attr-modifier",
    "define-options",
    "define-slots",
    "define-model",
    "v-bind-same-name-shorthand",
};

#[derive(Debug, Clone, Default)]
pub struct NoUnsupportedFeaturesOptions {
    pub version_range: Option<Vec<Interval>>,
    pub ignores: FxHashSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNoUnsupportedFeatures {
    version: Option<String>,
    #[serde(default)]
    ignores: Vec<String>,
}

impl NoUnsupportedFeaturesOptions {
    /// Parse ESLint positional options for `vue/no-unsupported-features`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawNoUnsupportedFeatures =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let version_range = match parsed.version {
            Some(ver) => Some(
                parse_semver_range(&ver)
                    .ok_or_else(|| format!("Invalid Vue.js semver range '{ver}'."))?,
            ),
            None => None,
        };
        let mut ignores = FxHashSet::default();
        for name in parsed.ignores {
            if !VALID_SYNTAX_NAMES.contains(name.as_str()) {
                return Err(format!("Unknown syntax name '{name}'."));
            }
            if !ignores.insert(name.clone()) {
                return Err(format!("Duplicate ignored syntax '{name}'."));
            }
        }
        Ok(Self { version_range, ignores })
    }
}

// ---------------------------------------------------------------------------
// Lightweight semver range subset check (mirrors `semver.subset(userRange, featureRange)`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ver(u32, u32, u32);

#[derive(Debug, Clone, Copy)]
pub struct Interval {
    /// Inclusive lower bound (`None` = -inf).
    lo: Option<Ver>,
    /// Exclusive upper bound (`None` = +inf).
    hi: Option<Ver>,
}

impl Interval {
    fn is_subset_of(self, allowed: &[Interval]) -> bool {
        // Every version in `self` must fall inside the union of `allowed`.
        let mut merged: Vec<Interval> = allowed.to_vec();
        merged.sort_by_key(|iv| iv.lo);
        let mut combined: Vec<Interval> = Vec::new();
        for iv in merged {
            if let Some(last) = combined.last_mut()
                && match (last.hi, iv.lo) {
                    (Some(lhi), Some(rlo)) => lhi >= rlo,
                    (None, _) | (Some(_), None) => true,
                }
            {
                last.hi = match (last.hi, iv.hi) {
                    (None, _) | (_, None) => None,
                    (Some(a), Some(b)) => Some(a.max(b)),
                };
            } else {
                combined.push(iv);
            }
        }
        combined.iter().any(|a| {
            let lo_ok = match (a.lo, self.lo) {
                (None, _) => true,
                (Some(_), None) => false,
                (Some(alo), Some(slo)) => slo >= alo,
            };
            let hi_ok = match (a.hi, self.hi) {
                (None, _) => true,
                (Some(_), None) => false,
                (Some(ahi), Some(shi)) => shi <= ahi,
            };
            lo_ok && hi_ok
        })
    }
}

fn parse_ver_parts(s: &str) -> Option<(u32, Option<u32>, Option<u32>)> {
    let core = s.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = match parts.next() {
        Some("x" | "X" | "*") | None => None,
        Some(m) => Some(m.parse::<u32>().ok()?),
    };
    let patch = match parts.next() {
        Some("x" | "X" | "*") | None => None,
        Some(p) => Some(p.parse::<u32>().ok()?),
    };
    Some((major, minor, patch))
}

fn parse_semver_range(range: &str) -> Option<Vec<Interval>> {
    let mut intervals = Vec::new();
    for branch in range.split("||") {
        let mut lo: Option<Ver> = None;
        let mut hi: Option<Ver> = None;
        let raw_tokens: Vec<&str> = branch.split_whitespace().collect();
        if raw_tokens.is_empty() {
            continue;
        }
        // Merge standalone comparator operators with their following version token (e.g. `>= 3.2.0`).
        let mut tokens: Vec<String> = Vec::with_capacity(raw_tokens.len());
        let mut k = 0;
        while k < raw_tokens.len() {
            if matches!(raw_tokens[k], ">=" | ">" | "<=" | "<" | "^" | "~" | "=")
                && k + 1 < raw_tokens.len()
            {
                tokens.push(format!("{}{}", raw_tokens[k], raw_tokens[k + 1]));
                k += 2;
            } else {
                tokens.push(raw_tokens[k].to_string());
                k += 1;
            }
        }
        let mut i = 0;
        while i < tokens.len() {
            // Hyphen range: `A - B`
            if i + 2 < tokens.len() && tokens[i + 1] == "-" {
                let (a_maj, a_min, a_pat) = parse_ver_parts(&tokens[i])?;
                let (b_maj, b_min, b_pat) = parse_ver_parts(&tokens[i + 2])?;
                let low = Ver(a_maj, a_min.unwrap_or(0), a_pat.unwrap_or(0));
                let high = match (b_min, b_pat) {
                    (None, _) => Ver(b_maj.saturating_add(1), 0, 0),
                    (Some(m), None) => Ver(b_maj, m.saturating_add(1), 0),
                    (Some(m), Some(p)) => Ver(b_maj, m, p.saturating_add(1)),
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
                i += 3;
                continue;
            }
            let tok = tokens[i].as_str();
            i += 1;
            if tok == "*" || tok == "x" || tok == "X" {
                continue;
            }
            if let Some(rest) = tok.strip_prefix(">=") {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let v = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                lo = Some(lo.map_or(v, |cur| cur.max(v)));
            } else if let Some(rest) = tok.strip_prefix('>') {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let v = match (min, pat) {
                    (None, _) => Ver(maj.saturating_add(1), 0, 0),
                    (Some(m), None) => Ver(maj, m.saturating_add(1), 0),
                    (Some(m), Some(p)) => Ver(maj, m, p.saturating_add(1)),
                };
                lo = Some(lo.map_or(v, |cur| cur.max(v)));
            } else if let Some(rest) = tok.strip_prefix("<=") {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let v = match (min, pat) {
                    (None, _) => Ver(maj.saturating_add(1), 0, 0),
                    (Some(m), None) => Ver(maj, m.saturating_add(1), 0),
                    (Some(m), Some(p)) => Ver(maj, m, p.saturating_add(1)),
                };
                hi = Some(hi.map_or(v, |cur| cur.min(v)));
            } else if let Some(rest) = tok.strip_prefix('<') {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let v = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                hi = Some(hi.map_or(v, |cur| cur.min(v)));
            } else if let Some(rest) = tok.strip_prefix('^') {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let m = min.unwrap_or(0);
                let p = pat.unwrap_or(0);
                let low = Ver(maj, m, p);
                let high = if maj > 0 {
                    Ver(maj.saturating_add(1), 0, 0)
                } else if m > 0 {
                    Ver(0, m.saturating_add(1), 0)
                } else {
                    Ver(0, 0, p.saturating_add(1))
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
            } else if let Some(rest) = tok.strip_prefix('~') {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let low = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                let high = match min {
                    None => Ver(maj.saturating_add(1), 0, 0),
                    Some(m) => Ver(maj, m.saturating_add(1), 0),
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
            } else {
                let rest = tok.strip_prefix('=').unwrap_or(tok);
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let low = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                let high = match (min, pat) {
                    (None, _) => Ver(maj.saturating_add(1), 0, 0),
                    (Some(m), None) => Ver(maj, m.saturating_add(1), 0),
                    (Some(m), Some(p)) => Ver(maj, m, p.saturating_add(1)),
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
            }
        }
        intervals.push(Interval { lo, hi });
    }
    if intervals.is_empty() { None } else { Some(intervals) }
}

fn is_feature_unsupported(
    user_range: &[Interval],
    feature_name: &str,
    supported_spec: &str,
    ignores: &FxHashSet<String>,
) -> bool {
    if ignores.contains(feature_name) {
        return false;
    }
    let Some(supported) = parse_semver_range(supported_spec) else {
        return false;
    };
    !user_range.iter().all(|iv| iv.is_subset_of(&supported))
}

// ---------------------------------------------------------------------------
// Rule execution
// ---------------------------------------------------------------------------

#[expect(clippy::struct_excessive_bools)]
struct ForbiddenFlags {
    style_css_vars_injection: bool,
    is_attribute_with_vue_prefix: bool,
    v_memo: bool,
    v_bind_prop_modifier_shorthand: bool,
    v_bind_attr_modifier: bool,
    define_options: bool,
    define_slots: bool,
    define_model: bool,
    v_bind_same_name_shorthand: bool,
}

impl ForbiddenFlags {
    fn from_options(opts: &NoUnsupportedFeaturesOptions) -> Option<Self> {
        let user_range = opts.version_range.as_deref()?;
        let f = |name: &str, spec: &str| {
            is_feature_unsupported(user_range, name, spec, &opts.ignores)
        };
        Some(Self {
            style_css_vars_injection: f("style-css-vars-injection", ">=3.0.3"),
            is_attribute_with_vue_prefix: f("is-attribute-with-vue-prefix", ">=3.1.0"),
            v_memo: f("v-memo", ">=3.2.0"),
            v_bind_prop_modifier_shorthand: f("v-bind-prop-modifier-shorthand", ">=3.2.0"),
            v_bind_attr_modifier: f("v-bind-attr-modifier", ">=3.2.0"),
            define_options: f("define-options", ">=3.3.0"),
            define_slots: f("define-slots", ">=3.3.0"),
            define_model: f("define-model", ">=3.4.0"),
            v_bind_same_name_shorthand: f("v-bind-same-name-shorthand", ">=3.4.0"),
        })
    }
}

pub fn check(
    doc: &SfcDocument<'_>,
    opts: &NoUnsupportedFeaturesOptions,
    out: &mut Vec<Finding>,
) {
    let Some(flags) = ForbiddenFlags::from_options(opts) else {
        return;
    };

    // Script block checks (`define-options`, `define-slots`, `define-model`)
    let has_normal_script = doc.scripts.iter().any(|s| !s.setup);
    for script in &doc.scripts {
        if script.setup
            && (flags.define_options || flags.define_slots || flags.define_model)
            && let Some(program) = doc.parse_script(script)
        {
            check_script_setup_macros(
                program,
                script.content,
                script.content_span.start,
                script.block_span.start,
                has_normal_script,
                &flags,
                out,
            );
        }
    }

    // Style block checks (`style-css-vars-injection`)
    if flags.style_css_vars_injection {
        for style in &doc.styles {
            for (outer_span, _, _) in crate::sfc::iter_style_v_bind_expressions(style) {
                out.push(Finding {
                    rule: RULE_NAME,
                    message:
                        "SFC CSS variable injection is not supported until Vue.js \"3.0.3\"."
                            .to_string(),
                    start: outer_span.start,
                    end: outer_span.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    // Template checks
    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        walk_template(root, tmpl_id, doc.source, &flags, out);
    }
}

fn check_script_setup_macros(
    program: &Program<'_>,
    script_src: &str,
    base: u32,
    script_block_start: u32,
    has_normal_script: bool,
    flags: &ForbiddenFlags,
    out: &mut Vec<Finding>,
) {
    struct MacroVisitor<'a> {
        script_src: &'a str,
        base: u32,
        script_block_start: u32,
        has_normal_script: bool,
        flags: &'a ForbiddenFlags,
        out: &'a mut Vec<Finding>,
    }

    impl<'a> Visit<'a> for MacroVisitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::Identifier(id) = unwrap_parens(&call.callee) {
                match id.name.as_str() {
                    "defineOptions" if self.flags.define_options => {
                        let edits = if !self.has_normal_script
                            && let Some(arg) = call.arguments.first()
                        {
                            let arg_span = oxc_span::GetSpan::span(arg);
                            let arg_text =
                                &self.script_src[arg_span.start as usize..arg_span.end as usize];
                            vec![
                                Edit {
                                    start: self.script_block_start,
                                    end: self.script_block_start,
                                    text: format!("<script>\nexport default {arg_text}\n</script>\n"),
                                },
                                Edit {
                                    start: self.base + call.span.start,
                                    end: self.base + call.span.end,
                                    text: String::new(),
                                },
                            ]
                        } else {
                            Vec::new()
                        };
                        self.out.push(Finding {
                            rule: RULE_NAME,
                            message: "`defineOptions()` macros are not supported until Vue.js \"3.3.0\".".to_string(),
                            start: self.base + call.span.start,
                            end: self.base + call.span.end,
                            edits,
                        });
                    }
                    "defineSlots" if self.flags.define_slots => {
                        self.out.push(Finding {
                            rule: RULE_NAME,
                            message: "`defineSlots()` macros are not supported until Vue.js \"3.3.0\".".to_string(),
                            start: self.base + call.span.start,
                            end: self.base + call.span.end,
                            edits: Vec::new(),
                        });
                    }
                    "defineModel" if self.flags.define_model => {
                        self.out.push(Finding {
                            rule: RULE_NAME,
                            message: "`defineModel()` macros are not supported until Vue.js \"3.4.0\".".to_string(),
                            start: self.base + call.span.start,
                            end: self.base + call.span.end,
                            edits: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
            walk::walk_call_expression(self, call);
        }
    }

    let mut v = MacroVisitor {
        script_src,
        base,
        script_block_start,
        has_normal_script,
        flags,
        out,
    };
    v.visit_program(program);
}

fn walk_template(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    flags: &ForbiddenFlags,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        if let NodeKind::Element(el) = &node.kind {
            if has_v_pre(el, source) {
                continue;
            }
            check_element_unsupported(el, source, flags, out);
            walk_template(root, id, source, flags, out);
        }
    }
}

fn check_element_unsupported(
    el: &Element<'_>,
    source: &str,
    flags: &ForbiddenFlags,
    out: &mut Vec<Finding>,
) {
    for attr in &el.attributes {
        match &attr.kind {
            AttributeKind::Plain => {
                let name = attr.name.slice(source);
                if flags.is_attribute_with_vue_prefix
                    && name == "is"
                    && let Some(val) = attr.value
                    && val.span.slice(source).starts_with("vue:")
                {
                    let q = u32::from(val.quote != Quote::None);
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "`is=\"vue:\"` is not supported until Vue.js \"3.1.0\"."
                            .to_string(),
                        start: val.span.start.saturating_sub(q),
                        end: val.span.end + q,
                        edits: Vec::new(),
                    });
                }
            }
            AttributeKind::Vue(dir) => {
                let raw_name = dir.name.slice(source);
                let canon = canonical_directive_name(raw_name);

                if flags.v_memo && canon == "memo" {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "`v-memo` is not supported until Vue.js \"3.2.0\".".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                }

                if flags.v_bind_prop_modifier_shorthand && raw_name == "." {
                    let attr_span = attr.span();
                    let arg_text = dir.argument.map_or("", |a| a.span.slice(source));
                    let mut mods = String::new();
                    for m in &dir.modifiers {
                        mods.push('.');
                        mods.push_str(m.slice(source));
                    }
                    let val_part = attr.value.map_or_else(String::new, |v| {
                        let q = u32::from(v.quote != Quote::None);
                        let vs = Span::new(v.span.start.saturating_sub(q), v.span.end + q);
                        format!("={}", vs.slice(source))
                    });
                    out.push(Finding {
                        rule: RULE_NAME,
                        message:
                            "`.prop` shorthand is not supported until Vue.js \"3.2.0\".".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: vec![Edit {
                            start: attr_span.start,
                            end: attr_span.end,
                            text: format!(":{arg_text}.prop{mods}{val_part}"),
                        }],
                    });
                }

                if flags.v_bind_attr_modifier && canon == "bind" {
                    for &m in &dir.modifiers {
                        if m.slice(source) == "attr" {
                            out.push(Finding {
                                rule: RULE_NAME,
                                message:
                                    "`.attr` modifiers on `v-bind` are not supported until Vue.js \"3.2.0\"."
                                        .to_string(),
                                start: m.start,
                                end: m.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                }

                if flags.v_bind_same_name_shorthand
                    && canon == "bind"
                    && attr.value.is_none()
                    && let Some(arg) = dir.argument
                    && !arg.dynamic
                {
                    let attr_span = attr.span();
                    let prop_camel = crate::casing::camel_case(arg.span.slice(source));
                    out.push(Finding {
                        rule: RULE_NAME,
                        message:
                            "`v-bind` same-name shorthand is not supported until Vue.js \"3.4.0\"."
                                .to_string(),
                        start: attr_span.start,
                        end: attr_span.end,
                        edits: vec![Edit {
                            start: attr_span.end,
                            end: attr_span.end,
                            text: format!("=\"{prop_camel}\""),
                        }],
                    });
                }
            }
            _ => {}
        }
    }
}
