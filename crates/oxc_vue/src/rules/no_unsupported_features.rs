//! Native `vue/no-unsupported-features` rule with built-in semver range subset checking.

use oxc_allocator::Allocator;
use oxc_ast::ast::{CallExpression, Expression, Program};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span,
    ast::{AttributeKind, Element, NodeId, NodeKind, Quote, Root},
};
use oxc_parser::Source;
use oxc_span::SourceType;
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
    "slot-scope-attribute",
    "dynamic-directive-arguments",
    "v-slot",
    "script-setup",
    "style-css-vars-injection",
    "v-model-argument",
    "v-model-custom-modifiers",
    "v-is",
    "is-attribute-with-vue-prefix",
    "v-memo",
    "v-bind-prop-modifier-shorthand",
    "v-bind-attr-modifier",
    "define-options",
    "define-slots",
    "define-model",
    "v-bind-same-name-shorthand",
};

static BUILTIN_V_MODEL_MODIFIERS: Set<&'static str> = phf_set! { "lazy", "number", "trim" };

#[derive(Debug, Clone, Default)]
pub struct NoUnsupportedFeaturesOptions {
    pub version: Option<String>,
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
        let mut ignores = FxHashSet::default();
        for name in parsed.ignores {
            if !VALID_SYNTAX_NAMES.contains(name.as_str()) {
                return Err(format!("Unknown syntax name '{name}'."));
            }
            if !ignores.insert(name.clone()) {
                return Err(format!("Duplicate ignored syntax '{name}'."));
            }
        }
        Ok(Self { version: parsed.version, ignores })
    }
}

// ---------------------------------------------------------------------------
// Lightweight semver range subset check (mirrors `semver.subset(userRange, featureRange)`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ver(u32, u32, u32);

#[derive(Clone, Copy)]
struct Interval {
    /// Inclusive lower bound (`None` = -inf).
    lo: Option<Ver>,
    /// Exclusive upper bound (`None` = +inf).
    hi: Option<Ver>,
}

impl Interval {
    fn is_subset_of(self, allowed: &[Interval]) -> bool {
        // Every version in `self` must fall inside the union of `allowed`.
        // Since `allowed` has at most 2 disjoint intervals (e.g. `>=2.7.0 <3.0.0 || >=3.0.3`),
        // sort and merge `allowed` then check containment.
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
        let tokens: Vec<&str> = branch.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let mut i = 0;
        while i < tokens.len() {
            // Hyphen range: `A - B`
            if i + 2 < tokens.len() && tokens[i + 1] == "-" {
                let (a_maj, a_min, a_pat) = parse_ver_parts(tokens[i])?;
                let (b_maj, b_min, b_pat) = parse_ver_parts(tokens[i + 2])?;
                let low = Ver(a_maj, a_min.unwrap_or(0), a_pat.unwrap_or(0));
                let high = match (b_min, b_pat) {
                    (None, _) => Ver(b_maj + 1, 0, 0),
                    (Some(m), None) => Ver(b_maj, m + 1, 0),
                    (Some(m), Some(p)) => Ver(b_maj, m, p + 1),
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
                i += 3;
                continue;
            }
            let tok = tokens[i];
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
                    (None, _) => Ver(maj + 1, 0, 0),
                    (Some(m), None) => Ver(maj, m + 1, 0),
                    (Some(m), Some(p)) => Ver(maj, m, p + 1),
                };
                lo = Some(lo.map_or(v, |cur| cur.max(v)));
            } else if let Some(rest) = tok.strip_prefix("<=") {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let v = match (min, pat) {
                    (None, _) => Ver(maj + 1, 0, 0),
                    (Some(m), None) => Ver(maj, m + 1, 0),
                    (Some(m), Some(p)) => Ver(maj, m, p + 1),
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
                    Ver(maj + 1, 0, 0)
                } else if m > 0 {
                    Ver(0, m + 1, 0)
                } else {
                    Ver(0, 0, p + 1)
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
            } else if let Some(rest) = tok.strip_prefix('~') {
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let low = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                let high = match min {
                    None => Ver(maj + 1, 0, 0),
                    Some(m) => Ver(maj, m + 1, 0),
                };
                lo = Some(lo.map_or(low, |cur| cur.max(low)));
                hi = Some(hi.map_or(high, |cur| cur.min(high)));
            } else {
                let rest = tok.strip_prefix('=').unwrap_or(tok);
                let (maj, min, pat) = parse_ver_parts(rest)?;
                let low = Ver(maj, min.unwrap_or(0), pat.unwrap_or(0));
                let high = match (min, pat) {
                    (None, _) => Ver(maj + 1, 0, 0),
                    (Some(m), None) => Ver(maj, m + 1, 0),
                    (Some(m), Some(p)) => Ver(maj, m, p + 1),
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
    slot_scope_attribute: bool,
    dynamic_directive_arguments: bool,
    v_slot: bool,
    script_setup: bool,
    style_css_vars_injection: bool,
    v_model_argument: bool,
    v_model_custom_modifiers: bool,
    v_is: bool,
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
        let ver = opts.version.as_deref()?;
        let user_range = parse_semver_range(ver)?;
        let f = |name: &str, spec: &str| {
            is_feature_unsupported(&user_range, name, spec, &opts.ignores)
        };
        Some(Self {
            slot_scope_attribute: f("slot-scope-attribute", ">=2.5.0 <3.0.0"),
            dynamic_directive_arguments: f("dynamic-directive-arguments", ">=2.6.0"),
            v_slot: f("v-slot", ">=2.6.0"),
            script_setup: f("script-setup", ">=2.7.0"),
            style_css_vars_injection: f("style-css-vars-injection", ">=3.0.3 || >=2.7.0 <3.0.0"),
            v_model_argument: f("v-model-argument", ">=3.0.0"),
            v_model_custom_modifiers: f("v-model-custom-modifiers", ">=3.0.0"),
            v_is: f("v-is", ">=3.0.0"),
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

    // Script block checks (`script-setup`, `define-options`, `define-slots`, `define-model`)
    let has_normal_script = doc.scripts.iter().any(|s| !s.setup);
    for script in &doc.scripts {
        if script.setup {
            if flags.script_setup {
                // Report on the `setup` attribute inside `<script setup>` start tag.
                let start_tag_str = script.start_tag.slice(doc.source);
                let (s, e) = find_attr_span_in_tag(start_tag_str, script.start_tag.start, "setup")
                    .unwrap_or((script.start_tag.start, script.start_tag.end));
                out.push(Finding {
                    rule: RULE_NAME,
                    message: "`<script setup>` is not supported until Vue.js \"2.7.0\".".to_string(),
                    start: s,
                    end: e,
                    edits: Vec::new(),
                });
            }
            if flags.define_options || flags.define_slots || flags.define_model {
                let allocator = Allocator::default();
                let parsed =
                    Source::from_str(script.content, script_source_type(script.lang), &allocator)
                        .parse();
                if parsed.diagnostics.is_empty() {
                    check_script_setup_macros(
                        &parsed.program,
                        script.content,
                        script.content_span.start,
                        script.block_span.start,
                        has_normal_script,
                        &flags,
                        out,
                    );
                }
            }
        }
    }

    // Style block checks (`style-css-vars-injection`)
    if flags.style_css_vars_injection {
        for style in &doc.styles {
            check_style_css_v_bind(style.content, style.content_span.start, out);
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

fn find_attr_span_in_tag(tag_str: &str, tag_start: u32, name: &str) -> Option<(u32, u32)> {
    let mut i = 0;
    while let Some(rel) = tag_str[i..].find(name) {
        let abs = i + rel;
        let before_ok = abs > 0 && tag_str.as_bytes()[abs - 1].is_ascii_whitespace();
        let after_idx = abs + name.len();
        let after_ok = after_idx >= tag_str.len()
            || matches!(tag_str.as_bytes()[after_idx], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'=' | b'/');
        if before_ok && after_ok {
            return Some((
                tag_start + u32::try_from(abs).unwrap_or(0),
                tag_start + u32::try_from(after_idx).unwrap_or(0),
            ));
        }
        i = abs + 1;
    }
    None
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

fn check_style_css_v_bind(content: &str, base: u32, out: &mut Vec<Finding>) {
    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(end) = content[i + 2..].find("*/") {
                i += 2 + end + 2;
                continue;
            }
            break;
        }
        if bytes[i..].starts_with(b"v-bind(") {
            let prev_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'-'
                    || bytes[i - 1] == b'_');
            if !prev_ident {
                let mut depth = 1usize;
                let mut j = i + "v-bind(".len();
                while j < bytes.len() && depth > 0 {
                    match bytes[j] {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    if depth > 0 {
                        j += 1;
                    }
                }
                if depth == 0 {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "SFC CSS variable injection is not supported until Vue.js \">=3.0.3 || >=2.7.0 <3.0.0\".".to_string(),
                        start: base + u32::try_from(i).unwrap_or(0),
                        end: base + u32::try_from(j + 1).unwrap_or(0),
                        edits: Vec::new(),
                    });
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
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
                if flags.slot_scope_attribute && name == "slot-scope" {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "`slot-scope` is not supported outside Vue.js \">=2.5.0 <3.0.0\"."
                            .to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                } else if flags.is_attribute_with_vue_prefix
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

                if flags.dynamic_directive_arguments
                    && let Some(arg) = dir.argument
                    && arg.dynamic
                {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "Dynamic arguments are not supported until Vue.js \"2.6.0\"."
                            .to_string(),
                        start: arg.span.start,
                        end: arg.span.end,
                        edits: Vec::new(),
                    });
                }

                if flags.v_slot && canon == "slot" {
                    let attr_span = attr.span();
                    let edits = if el.key == "template" {
                        build_v_slot_downgrade_edits(attr_span, dir, attr.value, source)
                    } else {
                        Vec::new()
                    };
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "`v-slot` is not supported until Vue.js \"2.6.0\".".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits,
                    });
                }

                if flags.v_model_argument
                    && canon == "model"
                    && let Some(arg) = dir.argument
                {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "Argument on `v-model` is not supported until Vue.js \"3.0.0\"."
                            .to_string(),
                        start: arg.span.start,
                        end: arg.span.end,
                        edits: Vec::new(),
                    });
                }

                if flags.v_model_custom_modifiers && canon == "model" {
                    for &m in &dir.modifiers {
                        if !BUILTIN_V_MODEL_MODIFIERS.contains(m.slice(source)) {
                            out.push(Finding {
                                rule: RULE_NAME,
                                message:
                                    "Custom modifiers on `v-model` are not supported until Vue.js \"3.0.0\"."
                                        .to_string(),
                                start: m.start,
                                end: m.end,
                                edits: Vec::new(),
                            });
                        }
                    }
                }

                if flags.v_is && canon == "is" {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: "`v-is` is not supported until Vue.js \"3.0.0\".".to_string(),
                        start: attr.name.start,
                        end: attr.name.end,
                        edits: Vec::new(),
                    });
                }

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

fn build_v_slot_downgrade_edits(
    attr_span: Span,
    dir: &oxc_htmlish_parser::ast::VueDirective,
    value: Option<oxc_htmlish_parser::ast::AttributeValue>,
    source: &str,
) -> Vec<Edit> {
    if !dir.modifiers.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    if let Some(arg) = dir.argument {
        let raw = arg.span.slice(source);
        if raw.contains('.') && !arg.dynamic {
            return Vec::new();
        }
        if arg.dynamic {
            let inner = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(raw);
            parts.push(format!(":slot=\"{inner}\""));
        } else {
            parts.push(format!("slot=\"{raw}\""));
        }
    }
    if let Some(val) = value {
        let q = u32::from(val.quote != Quote::None);
        let vs = Span::new(val.span.start.saturating_sub(q), val.span.end + q);
        parts.push(format!("slot-scope={}", vs.slice(source)));
    }
    if parts.is_empty() {
        parts.push("slot".to_string());
    }
    vec![Edit { start: attr_span.start, end: attr_span.end, text: parts.join(" ") }]
}

fn script_source_type(lang: Option<&str>) -> SourceType {
    match lang {
        Some("ts") => SourceType::ts(),
        Some("tsx") => SourceType::tsx(),
        Some("jsx") => SourceType::jsx(),
        _ => SourceType::mjs(),
    }
}
