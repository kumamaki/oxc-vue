//! Cross-block Vue custom-event / emit rules:
//! - `script/custom-event-name-casing`
//! - `vue/no-shadow-native-events`
//! - `script/no-unused-emit-declarations`
//! - `vue/prefer-single-event-payload`
//! - `script/require-explicit-emits`

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Expression, ObjectExpression, ObjectPropertyKind,
    Program, PropertyKey, Statement, TSSignature, TSType,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::{
    Span as HtmlSpan,
    ast::{AttributeKind, Interpolation, NodeId, NodeKind, Root},
};
use oxc_span::{GetSpan, Span};
use phf::{Set, phf_set};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Finding,
    casing::{camel_case, capitalize, is_camel_case, is_kebab_case},
    expr::{parse_expression, unwrap_parens},
    regex_match::PatternMatcher,
    rules::script_component_rules::collect_vue_objects,
    sfc::{SfcDocument, canonical_directive_name, has_v_pre},
};

pub const RULE_CUSTOM_EVENT_NAME_CASING: &str = "vue/custom-event-name-casing";
pub const RULE_NO_SHADOW_NATIVE_EVENTS: &str = "vue/no-shadow-native-events";
pub const RULE_NO_UNUSED_EMIT_DECLARATIONS: &str = "vue/no-unused-emit-declarations";
pub const RULE_PREFER_SINGLE_EVENT_PAYLOAD: &str = "vue/prefer-single-event-payload";
pub const RULE_REQUIRE_EXPLICIT_EMITS: &str = "vue/require-explicit-emits";

static DOM_EVENTS: Set<&'static str> = phf_set! {
    "copy", "cut", "paste", "compositionend", "compositionstart", "compositionupdate",
    "drag", "dragend", "dragenter", "dragexit", "dragleave", "dragover", "dragstart", "drop",
    "focus", "focusin", "focusout", "blur", "change", "beforeinput", "formdata", "input",
    "reset", "submit", "invalid", "fullscreenchange", "fullscreenerror", "load", "error",
    "keydown", "keypress", "keyup", "auxclick", "click", "contextmenu", "gotpointercapture",
    "lostpointercapture", "dblclick", "mousedown", "mouseenter", "mouseleave", "mousemove",
    "mouseout", "mouseover", "mouseup", "abort", "canplay", "canplaythrough", "durationchange",
    "emptied", "encrypted", "ended", "loadeddata", "loadedmetadata", "loadstart", "pause",
    "play", "playing", "progress", "ratechange", "seeked", "seeking", "stalled", "suspend",
    "timeupdate", "volumechange", "waiting", "select", "scroll", "scrollend", "touchcancel",
    "touchend", "touchmove", "touchstart", "pointerdown", "pointermove", "pointerup",
    "pointercancel", "pointerenter", "pointerleave", "pointerover", "pointerout", "beforetoggle",
    "toggle", "wheel", "animationcancel", "animationstart", "animationend", "animationiteration",
    "securitypolicyviolation", "transitioncancel", "transitionend", "transitionrun",
    "transitionstart",
};

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventNameCasing {
    CamelCase,
    KebabCase,
}

#[derive(Debug, Clone)]
pub struct CustomEventNameCasingOptions {
    pub casing: EventNameCasing,
    pub ignores: PatternMatcher,
}

impl Default for CustomEventNameCasingOptions {
    fn default() -> Self {
        Self { casing: EventNameCasing::CamelCase, ignores: PatternMatcher::default() }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCustomEventIgnores {
    #[serde(default)]
    ignores: Vec<String>,
}

impl CustomEventNameCasingOptions {
    /// Parse ESLint positional options for `vue/custom-event-name-casing`.
    ///
    /// # Errors
    ///
    /// Returns an error if options do not match the schema.
    pub fn from_eslint(raw: &[Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 2 {
            return Err(format!("Expected at most 2 options, received {}.", raw.len()));
        }
        let casing = match raw[0].as_str() {
            Some("camelCase") => EventNameCasing::CamelCase,
            Some("kebab-case") => EventNameCasing::KebabCase,
            _ => return Err("Expected first option to be 'camelCase' or 'kebab-case'.".to_string()),
        };
        let ignores = if let Some(obj) = raw.get(1) {
            let parsed: RawCustomEventIgnores =
                serde_json::from_value(obj.clone()).map_err(|error| error.to_string())?;
            PatternMatcher::compile(&parsed.ignores)?
        } else {
            PatternMatcher::default()
        };
        Ok(Self { casing, ignores })
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RequireExplicitEmitsOptions {
    pub allow_props: bool,
    pub ignore_mixins: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRequireExplicitEmits {
    #[serde(default)]
    allow_props: bool,
    #[serde(default)]
    ignore_mixins: bool,
}

impl RequireExplicitEmitsOptions {
    /// Parse ESLint positional options for `vue/require-explicit-emits`.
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
        let parsed: RawRequireExplicitEmits =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { allow_props: parsed.allow_props, ignore_mixins: parsed.ignore_mixins })
    }
}

#[derive(Debug, Default)]
pub struct CrossBlockEmitConfig {
    pub custom_event_name_casing: Option<CustomEventNameCasingOptions>,
    pub no_shadow_native_events: bool,
    pub no_unused_emit_declarations: bool,
    pub prefer_single_event_payload: bool,
    pub require_explicit_emits: Option<RequireExplicitEmitsOptions>,
}

impl CrossBlockEmitConfig {
    pub const fn any_enabled(&self) -> bool {
        self.custom_event_name_casing.is_some()
            || self.no_shadow_native_events
            || self.no_unused_emit_declarations
            || self.prefer_single_event_payload
            || self.require_explicit_emits.is_some()
    }
}

// ---------------------------------------------------------------------------
// Shared emit data structures
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct DeclaredEmit {
    name: Option<String>,
    /// Absolute byte span in the file.
    span: Span,
    /// Span of extra payload parameters (index >= 1 or >= 2 for call sigs) if `> 1` payload params.
    extra_payload_span: Option<Span>,
}

struct EmitCallSite {
    name: Option<String>,
    name_span: Option<Span>,
    /// Span from `args[2]` through `args.last()` when `args.len() > 2`.
    extra_payload_span: Option<Span>,
    /// Index of the owning component in `components` (`None` = template or unknown).
    owner_idx: Option<usize>,
    /// Whether this came from `this.$emit` / template `$emit` / setup `emit`.
    is_this_emit: bool,
}

struct ComponentEmitInfo {
    is_script_setup: bool,
    is_mixin: bool,
    has_mixins_option: bool,
    has_emits_decl: bool,
    has_unknown_emit: bool,
    declared_emits: Vec<DeclaredEmit>,
    declared_props: FxHashSet<String>,
    has_unknown_prop: bool,
    model_events: FxHashSet<String>,
    used_model_events: FxHashSet<String>,
    emit_passed_as_arg: bool,
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    filename: &str,
    config: &CrossBlockEmitConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }

    let mut components: Vec<ComponentEmitInfo> = Vec::new();
    let mut calls: Vec<EmitCallSite> = Vec::new();
    let mut template_owner_idx: Option<usize> = None;
    let mut setup_emit_var_name: Option<String> = None;

    for script in &doc.scripts {
        let Some(program) = doc.parse_script(script) else {
            continue;
        };
        analyze_program(
            program,
            filename,
            script.content_span.start,
            true,
            script.setup,
            &mut components,
            &mut calls,
            &mut template_owner_idx,
            &mut setup_emit_var_name,
        );
    }

    if let Some(root) = &doc.root
        && let Some(tmpl) = &doc.template
        && let Some(tmpl_id) = tmpl.node_id
    {
        collect_template_emit_calls(
            root,
            tmpl_id,
            doc.source,
            setup_emit_var_name.as_deref(),
            template_owner_idx,
            &mut calls,
        );
    }

    emit_findings(&components, &calls, config, out);
}

pub fn check_module(
    program: &Program<'_>,
    filename: &str,
    config: &CrossBlockEmitConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }
    let mut components: Vec<ComponentEmitInfo> = Vec::new();
    let mut calls: Vec<EmitCallSite> = Vec::new();
    let mut template_owner_idx: Option<usize> = None;
    let mut setup_emit_var_name: Option<String> = None;

    analyze_program(
        program,
        filename,
        0,
        false,
        false,
        &mut components,
        &mut calls,
        &mut template_owner_idx,
        &mut setup_emit_var_name,
    );

    emit_findings(&components, &calls, config, out);
}

// ---------------------------------------------------------------------------
// Script + Template extraction
// ---------------------------------------------------------------------------

#[expect(clippy::too_many_arguments)]
fn analyze_program(
    program: &Program<'_>,
    filename: &str,
    base: u32,
    is_sfc: bool,
    is_script_setup: bool,
    components: &mut Vec<ComponentEmitInfo>,
    calls: &mut Vec<EmitCallSite>,
    template_owner_idx: &mut Option<usize>,
    setup_emit_var_name: &mut Option<String>,
) {
    let is_jsx = Path::new(filename)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));

    if is_script_setup {
        let idx = components.len();
        let mut info = ComponentEmitInfo {
            is_script_setup: true,
            is_mixin: false,
            has_mixins_option: false,
            has_emits_decl: false,
            has_unknown_emit: false,
            declared_emits: Vec::new(),
            declared_props: FxHashSet::default(),
            has_unknown_prop: false,
            model_events: FxHashSet::default(),
            used_model_events: FxHashSet::default(),
            emit_passed_as_arg: false,
        };
        let mut emit_var_names = FxHashSet::default();

        for stmt in &program.body {
            collect_setup_macros_in_stmt(
                stmt,
                program,
                base,
                &mut info,
                &mut emit_var_names,
                setup_emit_var_name,
            );
        }

        // Collect all emit calls & check if emit var is passed as an argument.
        collect_calls_in_program(
            program,
            base,
            idx,
            &emit_var_names,
            &FxHashSet::default(),
            &mut info.emit_passed_as_arg,
            calls,
        );

        components.push(info);
        *template_owner_idx = Some(idx);
    }

    let vue_objects = collect_vue_objects(program, is_sfc, is_jsx);
    for vo in &vue_objects {
        let idx = components.len();
        let mut info = ComponentEmitInfo {
            is_script_setup: false,
            is_mixin: vo.is_mixin,
            has_mixins_option: false,
            has_emits_decl: false,
            has_unknown_emit: false,
            declared_emits: Vec::new(),
            declared_props: FxHashSet::default(),
            has_unknown_prop: false,
            model_events: FxHashSet::default(),
            used_model_events: FxHashSet::default(),
            emit_passed_as_arg: false,
        };
        extract_options_emits_and_props(vo.obj, program, base, &mut info);
        let (emit_vars, ctx_vars) = extract_setup_emit_params(vo.obj);
        collect_calls_in_obj(
            vo.obj,
            base,
            idx,
            &emit_vars,
            &ctx_vars,
            &mut info.emit_passed_as_arg,
            calls,
        );
        components.push(info);
        if template_owner_idx.is_none() && (vo.is_sfc_export || !vo.is_mixin) {
            *template_owner_idx = Some(idx);
        }
    }

    // Standalone `this.$emit(...)` outside recognized Vue objects (for `custom-event-name-casing`).
    if vue_objects.is_empty() && !is_script_setup {
        collect_standalone_dollar_emit(program, base, calls);
    }
}

fn collect_setup_macros_in_stmt(
    stmt: &Statement<'_>,
    program: &Program<'_>,
    base: u32,
    info: &mut ComponentEmitInfo,
    emit_var_names: &mut FxHashSet<String>,
    setup_emit_var_name: &mut Option<String>,
) {
    match stmt {
        Statement::ExpressionStatement(es) => {
            check_setup_macro_expr(
                &es.expression,
                None,
                program,
                base,
                info,
                emit_var_names,
                setup_emit_var_name,
            );
        }
        Statement::VariableDeclaration(v) => {
            for d in &v.declarations {
                if let Some(init) = &d.init {
                    let var_name = match &d.id {
                        BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                        _ => None,
                    };
                    check_setup_macro_expr(
                        init,
                        var_name,
                        program,
                        base,
                        info,
                        emit_var_names,
                        setup_emit_var_name,
                    );
                }
            }
        }
        _ => {}
    }
}

fn check_setup_macro_expr(
    expr: &Expression<'_>,
    var_name: Option<&str>,
    program: &Program<'_>,
    base: u32,
    info: &mut ComponentEmitInfo,
    emit_var_names: &mut FxHashSet<String>,
    setup_emit_var_name: &mut Option<String>,
) {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return;
    };
    let Expression::Identifier(callee) = unwrap_parens(&call.callee) else {
        return;
    };
    match callee.name.as_str() {
        "defineEmits" => {
            info.has_emits_decl = true;
            if let Some(name) = var_name {
                emit_var_names.insert(name.to_string());
                *setup_emit_var_name = Some(name.to_string());
            }
            if let Some(arg) = call.arguments.first().and_then(Argument::as_expression) {
                extract_emits_from_expr(arg, program, base, info);
            } else if let Some(type_args) = &call.type_arguments
                && let Some(first_ty) = type_args.params.first()
            {
                extract_emits_from_ts_type(
                    first_ty,
                    program,
                    base,
                    info,
                    &mut FxHashSet::default(),
                );
            }
        }
        "defineProps" => {
            if let Some(arg) = call.arguments.first().and_then(Argument::as_expression) {
                extract_props_from_expr(arg, info);
            } else if let Some(type_args) = &call.type_arguments
                && let Some(first_ty) = type_args.params.first()
            {
                extract_props_from_ts_type(first_ty, info);
            }
        }
        "withDefaults" => {
            if let Some(first) = call.arguments.first().and_then(Argument::as_expression) {
                check_setup_macro_expr(
                    first,
                    var_name,
                    program,
                    base,
                    info,
                    emit_var_names,
                    setup_emit_var_name,
                );
            }
        }
        "defineModel" => {
            let model_name = call
                .arguments
                .first()
                .and_then(Argument::as_expression)
                .and_then(string_literal_value)
                .unwrap_or("modelValue");
            let event_name = format!("update:{model_name}");
            info.model_events.insert(event_name.clone());
            if var_name.is_some() {
                info.used_model_events.insert(event_name);
            }
        }
        _ => {}
    }
}

fn extract_options_emits_and_props(
    obj: &ObjectExpression<'_>,
    program: &Program<'_>,
    base: u32,
    info: &mut ComponentEmitInfo,
) {
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            continue;
        };
        match prop_static_name(&p.key) {
            Some("emits") => {
                info.has_emits_decl = true;
                extract_emits_from_expr(&p.value, program, base, info);
            }
            Some("props") => {
                extract_props_from_expr(&p.value, info);
            }
            Some("mixins") => {
                info.has_mixins_option = true;
            }
            _ => {}
        }
    }
}

fn find_local_var_init<'a>(program: &'a Program<'a>, name: &str) -> Option<&'a Expression<'a>> {
    for stmt in &program.body {
        if let Statement::VariableDeclaration(v) = stmt {
            for d in &v.declarations {
                if let BindingPattern::BindingIdentifier(id) = &d.id
                    && id.name == name
                {
                    return d.init.as_ref();
                }
            }
        }
    }
    None
}

fn extract_emits_from_expr(
    expr: &Expression<'_>,
    program: &Program<'_>,
    base: u32,
    info: &mut ComponentEmitInfo,
) {
    match unwrap_parens(expr) {
        Expression::Identifier(id) => {
            if let Some(init) = find_local_var_init(program, id.name.as_str()) {
                extract_emits_from_expr(init, program, base, info);
            } else {
                info.has_unknown_emit = true;
            }
        }
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                match el {
                    oxc_ast::ast::ArrayExpressionElement::SpreadElement(_) => {
                        info.has_unknown_emit = true;
                    }
                    oxc_ast::ast::ArrayExpressionElement::Elision(_) => {}
                    _ => {
                        if let Some(e) = el.as_expression() {
                            if let Some(name) = string_literal_value(e) {
                                let s = e.span();
                                info.declared_emits.push(DeclaredEmit {
                                    name: Some(name.to_string()),
                                    span: Span::new(base + s.start, base + s.end),
                                    extra_payload_span: None,
                                });
                            } else {
                                info.has_unknown_emit = true;
                            }
                        }
                    }
                }
            }
        }
        Expression::ObjectExpression(obj) => {
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::SpreadProperty(_) => info.has_unknown_emit = true,
                    ObjectPropertyKind::ObjectProperty(p) => {
                        let name = prop_static_name(&p.key).map(str::to_string);
                        if name.is_none() {
                            info.has_unknown_emit = true;
                        }
                        let extra_payload_span = match unwrap_parens(&p.value) {
                            Expression::ArrowFunctionExpression(a) if a.params.items.len() > 1 => {
                                Some(Span::new(
                                    base + a.params.items[1].span.start,
                                    base + a.params.items.last().unwrap().span.end,
                                ))
                            }
                            Expression::FunctionExpression(f) if f.params.items.len() > 1 => {
                                Some(Span::new(
                                    base + f.params.items[1].span.start,
                                    base + f.params.items.last().unwrap().span.end,
                                ))
                            }
                            _ => None,
                        };
                        let ks = p.key.span();
                        info.declared_emits.push(DeclaredEmit {
                            name,
                            span: Span::new(base + ks.start, base + ks.end),
                            extra_payload_span,
                        });
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        let name = prop_static_name(&m.key).map(str::to_string);
                        if name.is_none() {
                            info.has_unknown_emit = true;
                        }
                        let extra_payload_span = if m.value.params.items.len() > 1 {
                            Some(Span::new(
                                base + m.value.params.items[1].span.start,
                                base + m.value.params.items.last().unwrap().span.end,
                            ))
                        } else {
                            None
                        };
                        let ks = m.key.span();
                        info.declared_emits.push(DeclaredEmit {
                            name,
                            span: Span::new(base + ks.start, base + ks.end),
                            extra_payload_span,
                        });
                    }
                }
            }
        }
        _ => info.has_unknown_emit = true,
    }
}

fn extract_emits_from_ts_type<'a>(
    ty: &TSType<'a>,
    program: &Program<'a>,
    base: u32,
    info: &mut ComponentEmitInfo,
    visited: &mut FxHashSet<&'a str>,
) {
    match ty {
        TSType::TSTypeLiteral(lit) => {
            extract_emits_from_ts_signatures(&lit.members, base, info);
        }
        TSType::TSFunctionType(ft) => {
            if let Some(first_param) = ft.params.items.first()
                && let Some(ta) = &first_param.type_annotation
            {
                let names = extract_ts_string_literal_names(&ta.type_annotation);
                let extra_payload_span = if ft.params.items.len() > 2 {
                    Some(Span::new(
                        base + ft.params.items[2].span.start,
                        base + ft.params.items.last().unwrap().span.end,
                    ))
                } else {
                    None
                };
                let sp = first_param.span;
                for name in names {
                    info.declared_emits.push(DeclaredEmit {
                        name: Some(name),
                        span: Span::new(base + sp.start, base + sp.end),
                        extra_payload_span,
                    });
                }
            }
        }
        TSType::TSTypeReference(tr) => {
            if let oxc_ast::ast::TSTypeName::IdentifierReference(id) = &tr.type_name {
                let mut resolved = false;
                for stmt in &program.body {
                    match stmt {
                        Statement::TSTypeAliasDeclaration(ta) if ta.id.name == id.name => {
                            if visited.insert(ta.id.name.as_str()) {
                                extract_emits_from_ts_type(
                                    &ta.type_annotation,
                                    program,
                                    base,
                                    info,
                                    visited,
                                );
                                visited.remove(ta.id.name.as_str());
                            }
                            resolved = true;
                        }
                        Statement::TSInterfaceDeclaration(iface) if iface.id.name == id.name => {
                            extract_emits_from_ts_signatures(&iface.body.body, base, info);
                            resolved = true;
                        }
                        Statement::ExportDeclaration(ed) => match &ed.declaration {
                            oxc_ast::ast::Declaration::TSTypeAliasDeclaration(ta)
                                if ta.id.name == id.name =>
                            {
                                if visited.insert(ta.id.name.as_str()) {
                                    extract_emits_from_ts_type(
                                        &ta.type_annotation,
                                        program,
                                        base,
                                        info,
                                        visited,
                                    );
                                    visited.remove(ta.id.name.as_str());
                                }
                                resolved = true;
                            }
                            oxc_ast::ast::Declaration::TSInterfaceDeclaration(iface)
                                if iface.id.name == id.name =>
                            {
                                extract_emits_from_ts_signatures(&iface.body.body, base, info);
                                resolved = true;
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
                if !resolved {
                    info.has_unknown_emit = true;
                }
            } else {
                info.has_unknown_emit = true;
            }
        }
        TSType::TSIntersectionType(inter) => {
            for t in &inter.types {
                extract_emits_from_ts_type(t, program, base, info, visited);
            }
        }
        TSType::TSParenthesizedType(p) => {
            extract_emits_from_ts_type(&p.type_annotation, program, base, info, visited);
        }
        _ => info.has_unknown_emit = true,
    }
}

fn extract_emits_from_ts_signatures(
    members: &[TSSignature<'_>],
    base: u32,
    info: &mut ComponentEmitInfo,
) {
    for member in members {
        match member {
            TSSignature::TSCallSignatureDeclaration(cs) => {
                // `(e: 'change', a: string, b: number): void`
                if let Some(first_param) = cs.params.items.first()
                    && let Some(ta) = &first_param.type_annotation
                {
                    let names = extract_ts_string_literal_names(&ta.type_annotation);
                    let extra_payload_span = if cs.params.items.len() > 2 {
                        Some(Span::new(
                            base + cs.params.items[2].span.start,
                            base + cs.params.items.last().unwrap().span.end,
                        ))
                    } else {
                        None
                    };
                    let sp = first_param.span;
                    for name in names {
                        info.declared_emits.push(DeclaredEmit {
                            name: Some(name),
                            span: Span::new(base + sp.start, base + sp.end),
                            extra_payload_span,
                        });
                    }
                }
            }
            TSSignature::TSPropertySignature(ps) => {
                // `change: [val1: string, val2: number]`
                if let Some(name) = prop_static_name(&ps.key) {
                    let extra_payload_span = ps.type_annotation.as_ref().and_then(|ta| {
                        if let TSType::TSTupleType(tup) = &ta.type_annotation
                            && tup.element_types.len() > 1
                        {
                            Some(Span::new(
                                base + tup.element_types[1].span().start,
                                base + tup.element_types.last().unwrap().span().end,
                            ))
                        } else {
                            None
                        }
                    });
                    let ks = ps.key.span();
                    info.declared_emits.push(DeclaredEmit {
                        name: Some(name.to_string()),
                        span: Span::new(base + ks.start, base + ks.end),
                        extra_payload_span,
                    });
                }
            }
            TSSignature::TSMethodSignature(ms) => {
                if let Some(name) = prop_static_name(&ms.key) {
                    let extra_payload_span = if ms.params.items.len() > 1 {
                        Some(Span::new(
                            base + ms.params.items[1].span.start,
                            base + ms.params.items.last().unwrap().span.end,
                        ))
                    } else {
                        None
                    };
                    let ks = ms.key.span();
                    info.declared_emits.push(DeclaredEmit {
                        name: Some(name.to_string()),
                        span: Span::new(base + ks.start, base + ks.end),
                        extra_payload_span,
                    });
                }
            }
            _ => {}
        }
    }
}

fn extract_ts_string_literal_names(ty: &TSType<'_>) -> Vec<String> {
    match ty {
        TSType::TSLiteralType(lit) => {
            if let oxc_ast::ast::TSLiteral::StringLiteral(s) = &lit.literal
                && let Some(v) = s.value.as_str()
            {
                return vec![v.to_string()];
            }
            Vec::new()
        }
        TSType::TSUnionType(u) => {
            let mut out = Vec::new();
            for t in &u.types {
                out.extend(extract_ts_string_literal_names(t));
            }
            out
        }
        _ => Vec::new(),
    }
}

fn extract_props_from_expr(expr: &Expression<'_>, info: &mut ComponentEmitInfo) {
    match unwrap_parens(expr) {
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                match el {
                    oxc_ast::ast::ArrayExpressionElement::SpreadElement(_) => {
                        info.has_unknown_prop = true;
                    }
                    oxc_ast::ast::ArrayExpressionElement::Elision(_) => {}
                    _ => {
                        if let Some(e) = el.as_expression() {
                            if let Some(name) = string_literal_value(e) {
                                info.declared_props.insert(name.to_string());
                            } else {
                                info.has_unknown_prop = true;
                            }
                        }
                    }
                }
            }
        }
        Expression::ObjectExpression(obj) => {
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::SpreadProperty(_) => info.has_unknown_prop = true,
                    ObjectPropertyKind::ObjectProperty(p) => {
                        if let Some(name) = prop_static_name(&p.key) {
                            info.declared_props.insert(name.to_string());
                        } else {
                            info.has_unknown_prop = true;
                        }
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        if let Some(name) = prop_static_name(&m.key) {
                            info.declared_props.insert(name.to_string());
                        }
                    }
                }
            }
        }
        _ => info.has_unknown_prop = true,
    }
}

fn extract_props_from_ts_type(ty: &TSType<'_>, info: &mut ComponentEmitInfo) {
    if let TSType::TSTypeLiteral(lit) = ty {
        for member in &lit.members {
            if let TSSignature::TSPropertySignature(ps) = member
                && let Some(name) = prop_static_name(&ps.key)
            {
                info.declared_props.insert(name.to_string());
            }
        }
    } else {
        info.has_unknown_prop = true;
    }
}

fn extract_setup_emit_params(obj: &ObjectExpression<'_>) -> (FxHashSet<String>, FxHashSet<String>) {
    let mut emit_vars = FxHashSet::default();
    let mut ctx_vars = FxHashSet::default();
    for prop in &obj.properties {
        let params = match prop {
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("setup") => {
                Some(&m.value.params)
            }
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("setup") => {
                match unwrap_parens(&p.value) {
                    Expression::FunctionExpression(f) => Some(&f.params),
                    Expression::ArrowFunctionExpression(a) => Some(&a.params),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(params) = params
            && let Some(second) = params.items.get(1)
        {
            let pat = match &second.pattern {
                BindingPattern::AssignmentPattern(a) => &a.left,
                other => other,
            };
            match pat {
                BindingPattern::BindingIdentifier(id) => {
                    ctx_vars.insert(id.name.as_str().to_string());
                }
                BindingPattern::ObjectPattern(op) => {
                    for bp in &op.properties {
                        if prop_static_name(&bp.key) == Some("emit")
                            && let BindingPattern::BindingIdentifier(id) = &bp.value
                        {
                            emit_vars.insert(id.name.as_str().to_string());
                        }
                    }
                }
                BindingPattern::ArrayPattern(_) | BindingPattern::AssignmentPattern(_) => {}
            }
        }
    }
    (emit_vars, ctx_vars)
}

fn collect_calls_in_program(
    program: &Program<'_>,
    base: u32,
    owner_idx: usize,
    emit_vars: &FxHashSet<String>,
    ctx_vars: &FxHashSet<String>,
    emit_passed_as_arg: &mut bool,
    calls: &mut Vec<EmitCallSite>,
) {
    let mut v = CallCollector {
        base,
        owner_idx: Some(owner_idx),
        emit_vars,
        ctx_vars,
        this_aliases: FxHashSet::default(),
        emit_passed_as_arg,
        calls,
    };
    v.visit_program(program);
}

fn collect_calls_in_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    owner_idx: usize,
    emit_vars: &FxHashSet<String>,
    ctx_vars: &FxHashSet<String>,
    emit_passed_as_arg: &mut bool,
    calls: &mut Vec<EmitCallSite>,
) {
    let mut v = CallCollector {
        base,
        owner_idx: Some(owner_idx),
        emit_vars,
        ctx_vars,
        this_aliases: FxHashSet::default(),
        emit_passed_as_arg,
        calls,
    };
    v.visit_object_expression(obj);
}

fn collect_standalone_dollar_emit(program: &Program<'_>, base: u32, calls: &mut Vec<EmitCallSite>) {
    let empty = FxHashSet::default();
    let mut dummy = false;
    let mut v = CallCollector {
        base,
        owner_idx: None,
        emit_vars: &empty,
        ctx_vars: &empty,
        this_aliases: FxHashSet::default(),
        emit_passed_as_arg: &mut dummy,
        calls,
    };
    v.visit_program(program);
}

struct CallCollector<'a> {
    base: u32,
    owner_idx: Option<usize>,
    emit_vars: &'a FxHashSet<String>,
    ctx_vars: &'a FxHashSet<String>,
    this_aliases: FxHashSet<String>,
    emit_passed_as_arg: &'a mut bool,
    calls: &'a mut Vec<EmitCallSite>,
}

impl CallCollector<'_> {
    fn is_this_or_alias(&self, expr: &Expression<'_>) -> bool {
        match unwrap_parens(expr) {
            Expression::ThisExpression(_) => true,
            Expression::Identifier(id) => self.this_aliases.contains(id.name.as_str()),
            _ => false,
        }
    }

    fn classify_callee(&self, callee: &Expression<'_>) -> (bool, bool) {
        match unwrap_parens(callee) {
            Expression::Identifier(id) if self.emit_vars.contains(id.name.as_str()) => (true, false),
            Expression::StaticMemberExpression(m) => self.classify_member(&m.object, m.property.name.as_str()),
            Expression::ChainExpression(c) => match &c.expression {
                oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                    self.classify_member(&m.object, m.property.name.as_str())
                }
                _ => (false, false),
            },
            _ => (false, false),
        }
    }

    fn classify_member(&self, object: &Expression<'_>, prop: &str) -> (bool, bool) {
        if prop == "$emit" {
            let is_this = self.is_this_or_alias(object);
            (is_this, is_this)
        } else if prop == "emit" {
            let is_ctx = matches!(
                unwrap_parens(object),
                Expression::Identifier(id) if self.ctx_vars.contains(id.name.as_str())
            );
            (is_ctx, false)
        } else {
            (false, false)
        }
    }
    fn arg_references_emit_or_ctx(&self, expr: &Expression<'_>) -> bool {
        match unwrap_parens(expr) {
            Expression::Identifier(id) => {
                self.emit_vars.contains(id.name.as_str())
                    || self.ctx_vars.contains(id.name.as_str())
            }
            Expression::StaticMemberExpression(m) => {
                if let Expression::Identifier(id) = unwrap_parens(&m.object) {
                    self.emit_vars.contains(id.name.as_str())
                        || self.ctx_vars.contains(id.name.as_str())
                } else {
                    false
                }
            }
            Expression::ObjectExpression(obj) => obj.properties.iter().any(|p| match p {
                ObjectPropertyKind::ObjectProperty(op) => {
                    self.arg_references_emit_or_ctx(&op.value)
                }
                _ => false,
            }),
            Expression::ArrayExpression(arr) => arr
                .elements
                .iter()
                .filter_map(oxc_ast::ast::ArrayExpressionElement::as_expression)
                .any(|e| self.arg_references_emit_or_ctx(e)),
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for CallCollector<'_> {
    fn visit_variable_declarator(&mut self, d: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &d.init
            && self.is_this_or_alias(init)
            && let BindingPattern::BindingIdentifier(id) = &d.id
        {
            self.this_aliases.insert(id.name.as_str().to_string());
        }
        walk::walk_variable_declarator(self, d);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // Check if emit or ctx is passed to another helper function.
        for arg in &call.arguments {
            if let Some(e) = arg.as_expression()
                && self.arg_references_emit_or_ctx(e)
            {
                *self.emit_passed_as_arg = true;
            }
        }

        let (is_emit_call, is_this_emit) = self.classify_callee(&call.callee);

        if is_emit_call {
            let first = call.arguments.first().and_then(Argument::as_expression);
            let (name, name_span) = match first {
                Some(e) => {
                    let s = e.span();
                    (
                        string_literal_value(e).map(str::to_string),
                        Some(Span::new(self.base + s.start, self.base + s.end)),
                    )
                }
                None => (None, None),
            };
            let extra_payload_span = if call.arguments.len() > 2 {
                Some(Span::new(
                    self.base + call.arguments[2].span().start,
                    self.base + call.arguments.last().unwrap().span().end,
                ))
            } else {
                None
            };
            self.calls.push(EmitCallSite {
                name,
                name_span,
                extra_payload_span,
                owner_idx: self.owner_idx,
                is_this_emit,
            });
        }
        walk::walk_call_expression(self, call);
    }
}

fn collect_template_emit_calls(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    setup_emit_var: Option<&str>,
    owner_idx: Option<usize>,
    calls: &mut Vec<EmitCallSite>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                scan_template_expr_for_emits(
                    Interpolation::expression(node.span),
                    source,
                    setup_emit_var,
                    owner_idx,
                    calls,
                );
            }
            NodeKind::Element(el) => {
                if has_v_pre(el, source) {
                    continue;
                }
                for attr in &el.attributes {
                    if let AttributeKind::Vue(dir) = &attr.kind
                        && let Some(val) = attr.value
                    {
                        let canon = canonical_directive_name(dir.name.slice(source));
                        if matches!(canon, "on" | "bind") {
                            scan_template_expr_for_emits(
                                val.span,
                                source,
                                setup_emit_var,
                                owner_idx,
                                calls,
                            );
                        }
                    }
                }
                collect_template_emit_calls(root, id, source, setup_emit_var, owner_idx, calls);
            }
            _ => {}
        }
    }
}

fn scan_template_expr_for_emits(
    span: HtmlSpan,
    source: &str,
    setup_emit_var: Option<&str>,
    owner_idx: Option<usize>,
    calls: &mut Vec<EmitCallSite>,
) {
    struct TmplEmitScanner<'a> {
        base: u32,
        setup_emit_var: Option<&'a str>,
        owner_idx: Option<usize>,
        calls: &'a mut Vec<EmitCallSite>,
    }

    impl<'a> Visit<'a> for TmplEmitScanner<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let is_emit = match unwrap_parens(&call.callee) {
                Expression::Identifier(id) => {
                    id.name == "$emit" || self.setup_emit_var == Some(id.name.as_str())
                }
                _ => false,
            };
            if is_emit {
                let first = call.arguments.first().and_then(Argument::as_expression);
                let (name, name_span) = match first {
                    Some(e) => {
                        let s = e.span();
                        (
                            string_literal_value(e).map(str::to_string),
                            Some(Span::new(self.base + s.start, self.base + s.end)),
                        )
                    }
                    None => (None, None),
                };
                let extra_payload_span = if call.arguments.len() > 2 {
                    Some(Span::new(
                        self.base + call.arguments[2].span().start,
                        self.base + call.arguments.last().unwrap().span().end,
                    ))
                } else {
                    None
                };
                self.calls.push(EmitCallSite {
                    name,
                    name_span,
                    extra_payload_span,
                    owner_idx: self.owner_idx,
                    is_this_emit: true,
                });
            }
            walk::walk_call_expression(self, call);
        }
    }

    let raw = span.slice(source);
    let leading = raw.len() - raw.trim_start().len();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let base = span.start + u32::try_from(leading).unwrap_or(0);
    let allocator = Allocator::default();
    if let Ok(expr) = parse_expression(&allocator, trimmed) {
        let mut scanner = TmplEmitScanner { base, setup_emit_var, owner_idx, calls };
        scanner.visit_expression(&expr);
    }
}

// ---------------------------------------------------------------------------
// Emit rule evaluations
// ---------------------------------------------------------------------------

fn emit_findings(
    components: &[ComponentEmitInfo],
    calls: &[EmitCallSite],
    config: &CrossBlockEmitConfig,
    out: &mut Vec<Finding>,
) {
    // 1. `script/custom-event-name-casing`
    if let Some(opts) = &config.custom_event_name_casing {
        let case_label = match opts.casing {
            EventNameCasing::CamelCase => "camelCase",
            EventNameCasing::KebabCase => "kebab-case",
        };
        for call in calls {
            let (Some(name), Some(span)) = (&call.name, call.name_span) else {
                continue;
            };
            let valid = name.split(':').all(|seg| match opts.casing {
                EventNameCasing::CamelCase => is_camel_case(seg),
                EventNameCasing::KebabCase => is_kebab_case(seg),
            });
            if !valid && !opts.ignores.is_match(name) {
                out.push(Finding {
                    rule: RULE_CUSTOM_EVENT_NAME_CASING,
                    message: format!("Custom event name '{name}' must be {case_label}."),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    // 2. `vue/no-shadow-native-events`
    if config.no_shadow_native_events {
        for comp in components {
            for decl in &comp.declared_emits {
                if let Some(name) = &decl.name
                    && DOM_EVENTS.contains(camel_case(name).as_str())
                {
                    out.push(Finding {
                        rule: RULE_NO_SHADOW_NATIVE_EVENTS,
                        message: format!("Avoid shadowing the native event \"{name}\"."),
                        start: decl.span.start,
                        end: decl.span.end,
                        edits: Vec::new(),
                    });
                }
            }
        }
        for call in calls {
            if let (Some(name), Some(span)) = (&call.name, call.name_span)
                && (call.owner_idx.is_some() || call.is_this_emit)
                && DOM_EVENTS.contains(camel_case(name).as_str())
            {
                out.push(Finding {
                    rule: RULE_NO_SHADOW_NATIVE_EVENTS,
                    message: format!("Avoid shadowing the native event \"{name}\"."),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    // 3. `script/no-unused-emit-declarations`
    if config.no_unused_emit_declarations {
        let any_passed_as_arg = components.iter().any(|c| c.emit_passed_as_arg);
        if !any_passed_as_arg {
            let mut used: FxHashSet<&str> = FxHashSet::default();
            for call in calls {
                if let Some(name) = &call.name {
                    used.insert(name.as_str());
                }
            }
            for comp in components {
                for ev in &comp.used_model_events {
                    used.insert(ev.as_str());
                }
            }
            for comp in components {
                for decl in &comp.declared_emits {
                    if let Some(name) = &decl.name
                        && !used.contains(name.as_str())
                    {
                        out.push(Finding {
                            rule: RULE_NO_UNUSED_EMIT_DECLARATIONS,
                            message: format!("`{name}` is defined as emit but never used."),
                            start: decl.span.start,
                            end: decl.span.end,
                            edits: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    // 4. `vue/prefer-single-event-payload`
    if config.prefer_single_event_payload {
        for comp in components {
            for decl in &comp.declared_emits {
                if let Some(span) = decl.extra_payload_span {
                    let name = decl.name.as_deref().unwrap_or("unknown");
                    out.push(Finding {
                        rule: RULE_PREFER_SINGLE_EVENT_PAYLOAD,
                        message: format!(
                            "Declare a single payload parameter instead of multiple parameters for the \"{name}\" event."
                        ),
                        start: span.start,
                        end: span.end,
                        edits: Vec::new(),
                    });
                }
            }
        }
        for call in calls {
            if let Some(span) = call.extra_payload_span
                && (call.owner_idx.is_some() || call.is_this_emit)
            {
                let name = call.name.as_deref().unwrap_or("unknown");
                out.push(Finding {
                    rule: RULE_PREFER_SINGLE_EVENT_PAYLOAD,
                    message: format!(
                        "Pass a single payload object instead of multiple arguments when emitting the \"{name}\" event."
                    ),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    // 5. `script/require-explicit-emits`
    if let Some(opts) = config.require_explicit_emits {
        for call in calls {
            let (Some(name), Some(span), Some(owner_idx)) =
                (&call.name, call.name_span, call.owner_idx)
            else {
                continue;
            };
            let comp = &components[owner_idx];
            if opts.ignore_mixins && (comp.is_mixin || comp.has_mixins_option) {
                continue;
            }
            if comp.has_unknown_emit || comp.model_events.contains(name.as_str()) {
                continue;
            }
            if comp.declared_emits.iter().any(|e| e.name.as_deref() == Some(name.as_str())) {
                continue;
            }
            if opts.allow_props {
                let on_prop = format!("on{}", capitalize(name));
                if comp.has_unknown_prop || comp.declared_props.contains(&on_prop) {
                    continue;
                }
            }
            let emits_kind =
                if comp.is_script_setup { "`defineEmits`" } else { "`emits` option" };
            out.push(Finding {
                rule: RULE_REQUIRE_EXPLICIT_EMITS,
                message: format!(
                    "The \"{name}\" event has been triggered but not declared on {emits_kind}."
                ),
                start: span.start,
                end: span.end,
                edits: Vec::new(),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn prop_static_name<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StaticStringLiteral(lit) => lit.value.as_str(),
        _ => None,
    }
}

fn string_literal_value<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    crate::expr::string_literal_value(expr)
}
