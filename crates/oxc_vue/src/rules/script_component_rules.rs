//! Component-structure and script-level Vue rules:
//! - `vue/component-api-style`
//! - `script/define-macros-order`
//! - `script/order-in-components`
//! - `vue/match-component-file-name`
//! - `vue/require-expose`
//! - `vue/sort-keys`
//! - `vue/jsx-uses-vars` (ESLint-only marker; OXC tracks JSX usage natively)

use std::path::Path;

use cow_utils::CowUtils;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionBody, ArrowFunctionExpression, BinaryOperator, BindingPattern,
    CallExpression, ExportDefaultDeclarationKind, Expression, Function, ObjectExpression,
    ObjectProperty, ObjectPropertyKind, Program, PropertyKey, Statement, UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType, Span};
use phf::{Set, phf_set};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Edit, Finding,
    casing::{kebab_case, pascal_case},
    expr::unwrap_parens,
    sfc::SfcDocument,
};

pub const RULE_COMPONENT_API_STYLE: &str = "vue/component-api-style";
pub const RULE_DEFINE_MACROS_ORDER: &str = "script/define-macros-order";
pub const RULE_ORDER_IN_COMPONENTS: &str = "script/order-in-components";
pub const RULE_MATCH_COMPONENT_FILE_NAME: &str = "vue/match-component-file-name";
pub const RULE_REQUIRE_EXPOSE: &str = "vue/require-expose";
pub const RULE_SORT_KEYS: &str = "vue/sort-keys";
pub const RULE_JSX_USES_VARS: &str = "vue/jsx-uses-vars";

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentApiAllows {
    pub script_setup: bool,
    pub composition: bool,
    pub composition_vue2: bool,
    pub options: bool,
}

#[derive(Debug, Clone)]
pub struct ComponentApiStyleOptions {
    pub allows_sfc: ComponentApiAllows,
    pub allows_other: ComponentApiAllows,
}

impl Default for ComponentApiStyleOptions {
    fn default() -> Self {
        Self {
            allows_sfc: ComponentApiAllows {
                script_setup: true,
                composition: true,
                composition_vue2: false,
                options: false,
            },
            allows_other: ComponentApiAllows {
                script_setup: false,
                composition: true,
                composition_vue2: false,
                options: false,
            },
        }
    }
}

impl ComponentApiStyleOptions {
    /// Parse ESLint positional options for `vue/component-api-style`.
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
        let styles: Vec<String> =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        if styles.is_empty() {
            return Err("Expected at least 1 API style.".to_string());
        }
        let mut sfc = ComponentApiAllows {
            script_setup: false,
            composition: false,
            composition_vue2: false,
            options: false,
        };
        let mut other = sfc;
        let mut seen = FxHashSet::default();
        for s in styles {
            if !seen.insert(s.clone()) {
                return Err(format!("Duplicate API style '{s}'."));
            }
            match s.as_str() {
                "script-setup" => sfc.script_setup = true,
                "composition" => {
                    sfc.composition = true;
                    other.composition = true;
                }
                "composition-vue2" => {
                    sfc.composition_vue2 = true;
                    other.composition_vue2 = true;
                }
                "options" => {
                    sfc.options = true;
                    other.options = true;
                }
                _ => return Err(format!("Unknown API style '{s}'.")),
            }
        }
        if !other.composition && !other.composition_vue2 && !other.options {
            other.composition = true;
            other.composition_vue2 = true;
            other.options = true;
        }
        Ok(Self { allows_sfc: sfc, allows_other: other })
    }
}

#[derive(Debug, Clone)]
pub struct DefineMacrosOrderOptions {
    pub order: Vec<String>,
    pub define_expose_last: bool,
}

impl Default for DefineMacrosOrderOptions {
    fn default() -> Self {
        Self {
            order: vec!["defineProps".to_string(), "defineEmits".to_string()],
            define_expose_last: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawDefineMacrosOrder {
    order: Option<Vec<String>>,
    #[serde(default)]
    define_expose_last: bool,
}

impl DefineMacrosOrderOptions {
    /// Parse ESLint positional options for `vue/define-macros-order`.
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
        let parsed: RawDefineMacrosOrder =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let order = parsed
            .order
            .unwrap_or_else(|| vec!["defineProps".to_string(), "defineEmits".to_string()]);
        let mut seen = FxHashSet::default();
        for name in &order {
            if name.is_empty() {
                return Err("Macro name cannot be empty.".to_string());
            }
            if !seen.insert(name.as_str()) {
                return Err(format!("Duplicate macro '{name}' in order."));
            }
        }
        if parsed.define_expose_last && order.iter().any(|m| m == "defineExpose") {
            return Err(
                "`defineExpose` macro can't be in the `order` array if `defineExposeLast` is true."
                    .to_string(),
            );
        }
        Ok(Self { order, define_expose_last: parsed.define_expose_last })
    }
}

#[derive(Debug, Clone)]
pub struct OrderInComponentsOptions {
    pub order_map: FxHashMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ComponentOrderEntry {
    One(String),
    Group(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOrderInComponents {
    order: Option<Vec<ComponentOrderEntry>>,
}

const LIFECYCLE_HOOKS_GROUP: &[&str] = &[
    "beforeCreate",
    "created",
    "beforeMount",
    "mounted",
    "beforeUpdate",
    "updated",
    "activated",
    "deactivated",
    "beforeUnmount",
    "unmounted",
    "beforeDestroy",
    "destroyed",
    "renderTracked",
    "renderTriggered",
    "errorCaptured",
];

const ROUTER_GUARDS_GROUP: &[&str] = &["beforeRouteEnter", "beforeRouteUpdate", "beforeRouteLeave"];

fn default_component_order() -> Vec<Vec<&'static str>> {
    vec![
        vec!["el"],
        vec!["name"],
        vec!["key"],
        vec!["parent"],
        vec!["functional"],
        vec!["delimiters", "comments"],
        vec!["components", "directives", "filters"],
        vec!["extends"],
        vec!["mixins"],
        vec!["provide", "inject"],
        ROUTER_GUARDS_GROUP.to_vec(),
        vec!["layout"],
        vec!["middleware"],
        vec!["validate"],
        vec!["scrollToTop"],
        vec!["transition"],
        vec!["loading"],
        vec!["inheritAttrs"],
        vec!["model"],
        vec!["props", "propsData"],
        vec!["emits"],
        vec!["slots"],
        vec!["expose"],
        vec!["setup"],
        vec!["asyncData"],
        vec!["data"],
        vec!["fetch"],
        vec!["head"],
        vec!["computed"],
        vec!["watch"],
        vec!["watchQuery"],
        LIFECYCLE_HOOKS_GROUP.to_vec(),
        vec!["methods"],
        vec!["template", "render"],
        vec!["renderError"],
    ]
}

impl Default for OrderInComponentsOptions {
    fn default() -> Self {
        let mut order_map = FxHashMap::default();
        for (idx, group) in default_component_order().into_iter().enumerate() {
            for name in group {
                order_map.insert(name.to_string(), idx);
            }
        }
        Self { order_map }
    }
}

impl OrderInComponentsOptions {
    /// Parse ESLint positional options for `vue/order-in-components`.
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
        let parsed: RawOrderInComponents =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let Some(entries) = parsed.order else {
            return Ok(Self::default());
        };
        let mut order_map = FxHashMap::default();
        for (idx, entry) in entries.into_iter().enumerate() {
            match entry {
                ComponentOrderEntry::One(name) => match name.as_str() {
                    "LIFECYCLE_HOOKS" => {
                        for &h in LIFECYCLE_HOOKS_GROUP {
                            order_map.insert(h.to_string(), idx);
                        }
                    }
                    "ROUTER_GUARDS" => {
                        for &g in ROUTER_GUARDS_GROUP {
                            order_map.insert(g.to_string(), idx);
                        }
                    }
                    _ => {
                        order_map.insert(name, idx);
                    }
                },
                ComponentOrderEntry::Group(names) => {
                    for name in names {
                        order_map.insert(name, idx);
                    }
                }
            }
        }
        Ok(Self { order_map })
    }
}

#[derive(Debug, Clone)]
pub struct MatchComponentFileNameOptions {
    pub extensions: Vec<String>,
    pub should_match_case: bool,
}

impl Default for MatchComponentFileNameOptions {
    fn default() -> Self {
        Self { extensions: vec!["jsx".to_string()], should_match_case: false }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawMatchComponentFileName {
    extensions: Option<Vec<String>>,
    #[serde(default)]
    should_match_case: bool,
}

impl MatchComponentFileNameOptions {
    /// Parse ESLint positional options for `vue/match-component-file-name`.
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
        let parsed: RawMatchComponentFileName =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self {
            extensions: parsed.extensions.unwrap_or_else(|| vec!["jsx".to_string()]),
            should_match_case: parsed.should_match_case,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

#[derive(Debug, Clone)]
pub struct SortKeysOptions {
    pub order: SortOrder,
    pub case_sensitive: bool,
    pub natural: bool,
    pub min_keys: usize,
    pub allow_line_separated_groups: bool,
    pub ignore_children_of: FxHashSet<String>,
    pub ignore_grandchildren_of: FxHashSet<String>,
}

impl Default for SortKeysOptions {
    fn default() -> Self {
        Self {
            order: SortOrder::Asc,
            case_sensitive: true,
            natural: false,
            min_keys: 2,
            allow_line_separated_groups: false,
            ignore_children_of: std::iter::once("model".to_string()).collect(),
            ignore_grandchildren_of: ["computed", "directives", "inject", "props", "watch"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSortKeysObject {
    case_sensitive: Option<bool>,
    ignore_children_of: Option<Vec<String>>,
    ignore_grandchildren_of: Option<Vec<String>>,
    min_keys: Option<usize>,
    #[serde(default)]
    natural: bool,
    #[serde(default)]
    allow_line_separated_groups: bool,
}

impl SortKeysOptions {
    /// Parse ESLint positional options for `vue/sort-keys`.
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
        let order = match raw[0].as_str() {
            Some("asc") => SortOrder::Asc,
            Some("desc") => SortOrder::Desc,
            _ => return Err("Expected first option to be 'asc' or 'desc'.".to_string()),
        };
        let mut opts = Self { order, ..Self::default() };
        if let Some(obj_val) = raw.get(1) {
            let parsed: RawSortKeysObject =
                serde_json::from_value(obj_val.clone()).map_err(|error| error.to_string())?;
            if let Some(cs) = parsed.case_sensitive {
                opts.case_sensitive = cs;
            }
            if let Some(children) = parsed.ignore_children_of {
                opts.ignore_children_of = children.into_iter().collect();
            }
            if let Some(grand) = parsed.ignore_grandchildren_of {
                opts.ignore_grandchildren_of = grand.into_iter().collect();
            }
            if let Some(min_keys) = parsed.min_keys {
                if min_keys < 2 {
                    return Err("minKeys must be at least 2.".to_string());
                }
                opts.min_keys = min_keys;
            }
            opts.natural = parsed.natural;
            opts.allow_line_separated_groups = parsed.allow_line_separated_groups;
        }
        Ok(opts)
    }
}

#[derive(Debug, Default)]
pub struct ScriptComponentConfig {
    pub component_api_style: Option<ComponentApiStyleOptions>,
    pub define_macros_order: Option<DefineMacrosOrderOptions>,
    pub order_in_components: Option<OrderInComponentsOptions>,
    pub match_component_file_name: Option<MatchComponentFileNameOptions>,
    pub require_expose: bool,
    pub sort_keys: Option<SortKeysOptions>,
}

impl ScriptComponentConfig {
    pub const fn any_enabled(&self) -> bool {
        self.component_api_style.is_some()
            || self.define_macros_order.is_some()
            || self.order_in_components.is_some()
            || self.match_component_file_name.is_some()
            || self.require_expose
            || self.sort_keys.is_some()
    }
}

// ---------------------------------------------------------------------------
// Entry points (SFC + JS/TS modules)
// ---------------------------------------------------------------------------

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    filename: &str,
    config: &ScriptComponentConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }

    let has_script_setup = doc.scripts.iter().any(|s| s.setup);

    // `vue/component-api-style`: check `<script setup>` start tag.
    if let Some(opts) = &config.component_api_style
        && !opts.allows_sfc.script_setup
    {
        for script in &doc.scripts {
            if script.setup {
                out.push(Finding {
                    rule: RULE_COMPONENT_API_STYLE,
                    message: format!(
                        "`<script setup>` is not allowed in your project. Use {} instead.",
                        build_allowed_phrase(opts.allows_sfc)
                    ),
                    start: script.start_tag.start,
                    end: script.start_tag.end,
                    edits: Vec::new(),
                });
            }
        }
    }

    let mut match_file_ctx = config
        .match_component_file_name
        .as_ref()
        .and_then(|opts| MatchFileNameState::new(filename, opts));

    for script in &doc.scripts {
        let allocator = Allocator::default();
        let source_type = script_source_type(script.lang);
        let parsed = Source::from_str(script.content, source_type, &allocator).parse();
        if !parsed.diagnostics.is_empty() {
            continue;
        }
        run_program_checks(
            &parsed.program,
            script.content,
            doc.source,
            filename,
            script.content_span.start,
            true,
            script.setup,
            has_script_setup,
            config,
            match_file_ctx.as_mut(),
            out,
        );
    }

    if let Some(state) = match_file_ctx {
        state.flush(out);
    }
}

pub fn check_module(
    source: &str,
    filename: &str,
    config: &ScriptComponentConfig,
    out: &mut Vec<Finding>,
) {
    if !config.any_enabled() {
        return;
    }
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::jsx());
    let parsed = Source::from_str(source, source_type, &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    let mut match_file_ctx = config
        .match_component_file_name
        .as_ref()
        .and_then(|opts| MatchFileNameState::new(filename, opts));

    run_program_checks(
        &parsed.program,
        source,
        source,
        filename,
        0,
        false,
        false,
        false,
        config,
        match_file_ctx.as_mut(),
        out,
    );

    if let Some(state) = match_file_ctx {
        state.flush(out);
    }
}

#[expect(clippy::too_many_arguments)]
fn run_program_checks(
    program: &Program<'_>,
    script_src: &str,
    full_src: &str,
    filename: &str,
    base: u32,
    is_sfc: bool,
    is_script_setup: bool,
    sfc_has_script_setup: bool,
    config: &ScriptComponentConfig,
    match_file_ctx: Option<&mut MatchFileNameState>,
    out: &mut Vec<Finding>,
) {
    if is_script_setup && let Some(opts) = &config.define_macros_order {
        check_define_macros_order(program, script_src, base, opts, out);
    }

    let is_jsx = Path::new(filename)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsx") || e.eq_ignore_ascii_case("tsx"));
    let vue_objects = collect_vue_objects(program, is_sfc, is_jsx);

    if let Some(opts) = &config.component_api_style {
        for vo in &vue_objects {
            let allows = if vo.is_sfc_export { opts.allows_sfc } else { opts.allows_other };
            check_component_api_style_obj(vo.obj, base, allows, out);
        }
    }

    if let Some(opts) = &config.order_in_components {
        for vo in &vue_objects {
            check_order_in_components_obj(vo.obj, script_src, full_src, base, opts, out);
        }
        if is_script_setup {
            for define_opts_obj in collect_define_options_objects(program) {
                check_order_in_components_obj(
                    define_opts_obj,
                    script_src,
                    full_src,
                    base,
                    opts,
                    out,
                );
            }
        }
    }

    if let Some(state) = match_file_ctx {
        for vo in &vue_objects {
            state.component_count += 1;
            if let Some(name_prop) = find_obj_prop(vo.obj, "name") {
                state.check_string_expr(&name_prop.value, base);
            }
        }
        if is_script_setup {
            for define_opts_obj in collect_define_options_objects(program) {
                state.component_count += 1;
                if let Some(name_prop) = find_obj_prop(define_opts_obj, "name") {
                    state.check_string_expr(&name_prop.value, base);
                }
            }
        }
        check_call_vue_component_names(program, base, state);
    }

    if config.require_expose && !sfc_has_script_setup {
        for vo in &vue_objects {
            if vo.is_mixin {
                continue;
            }
            check_require_expose_obj(vo.obj, base, out);
        }
    }

    if let Some(opts) = &config.sort_keys {
        let vue_obj_spans: FxHashSet<Span> = vue_objects.iter().map(|vo| vo.obj.span).collect();
        check_sort_keys(program, script_src, base, &vue_obj_spans, opts, out);
    }
}

// ---------------------------------------------------------------------------
// Shared Vue component object discovery
// ---------------------------------------------------------------------------

pub(crate) struct VueObjectInfo<'a> {
    pub(crate) obj: &'a ObjectExpression<'a>,
    pub(crate) is_sfc_export: bool,
    pub(crate) is_mixin: bool,
}

pub(crate) fn collect_vue_objects<'a>(
    program: &'a Program<'a>,
    is_sfc: bool,
    is_jsx: bool,
) -> Vec<VueObjectInfo<'a>> {
    struct Collector<'a> {
        out: Vec<VueObjectInfo<'a>>,
        seen: FxHashSet<Span>,
        component_fn_aliases: FxHashSet<String>,
    }

    impl<'a> Collector<'a> {
        fn push_obj(&mut self, obj: &'a ObjectExpression<'a>, is_sfc_export: bool, is_mixin: bool) {
            if self.seen.insert(obj.span) {
                self.out.push(VueObjectInfo { obj, is_sfc_export, is_mixin });
            }
        }

        fn check_export_expr(&mut self, expr: &'a Expression<'a>, is_sfc_export: bool, is_jsx: bool) {
            match unwrap_parens(expr) {
                Expression::ObjectExpression(obj) => {
                    if is_sfc_export || is_jsx {
                        self.push_obj(obj, is_sfc_export, false);
                    }
                }
                Expression::CallExpression(call) => {
                    if let Some((obj, is_mixin)) =
                        extract_vue_call_object(call, &self.component_fn_aliases)
                    {
                        self.push_obj(obj, is_sfc_export, is_mixin);
                    }
                }
                _ => {}
            }
        }
    }

    impl<'a> VueObjSink<'a> for Collector<'a> {
        fn push_call_obj(&mut self, obj: &'a ObjectExpression<'a>, is_mixin: bool) {
            self.push_obj(obj, false, is_mixin);
        }
        fn component_fn_aliases(&self) -> &FxHashSet<String> {
            &self.component_fn_aliases
        }
    }

    let mut component_fn_aliases = FxHashSet::default();
    for stmt in &program.body {
        if let Statement::VariableDeclaration(v) = stmt {
            for d in &v.declarations {
                if let BindingPattern::ObjectPattern(op) = &d.id
                    && let Some(init) = &d.init
                    && matches!(unwrap_parens(init), Expression::Identifier(id) if id.name == "Vue")
                {
                    for p in &op.properties {
                        if prop_static_name(&p.key) == Some("component")
                            && let BindingPattern::BindingIdentifier(id) = &p.value
                        {
                            component_fn_aliases.insert(id.name.as_str().to_string());
                        }
                    }
                }
            }
        }
    }

    let mut collector =
        Collector { out: Vec::new(), seen: FxHashSet::default(), component_fn_aliases };
    for stmt in &program.body {
        if let Statement::ExportDefaultDeclaration(exp) = stmt {
            match &exp.declaration {
                ExportDefaultDeclarationKind::ObjectExpression(obj) => {
                    if is_sfc || is_jsx {
                        collector.push_obj(obj, is_sfc, false);
                    }
                }
                ExportDefaultDeclarationKind::CallExpression(call) => {
                    if let Some((obj, is_mixin)) =
                        extract_vue_call_object(call, &collector.component_fn_aliases)
                    {
                        collector.push_obj(obj, is_sfc, is_mixin);
                    }
                }
                ExportDefaultDeclarationKind::ParenthesizedExpression(p) => {
                    collector.check_export_expr(&p.expression, is_sfc, is_jsx);
                }
                _ => {}
            }
        }
        collect_vue_calls_in_stmt(stmt, &mut collector);
    }
    collector.out
}

fn collect_vue_calls_in_stmt<'a>(stmt: &'a Statement<'a>, out: &mut impl VueObjSink<'a>) {
    match stmt {
        Statement::ExpressionStatement(s) => collect_vue_calls_in_expr(&s.expression, out),
        Statement::VariableDeclaration(v) => {
            for d in &v.declarations {
                if let Some(init) = &d.init {
                    collect_vue_calls_in_expr(init, out);
                }
            }
        }
        Statement::ReturnStatement(r) => {
            if let Some(arg) = &r.argument {
                collect_vue_calls_in_expr(arg, out);
            }
        }
        Statement::ExportDefaultDeclaration(e) => {
            if let Some(expr) = e.declaration.as_expression() {
                collect_vue_calls_in_expr(expr, out);
            }
        }
        Statement::BlockStatement(b) => {
            for s in &b.body {
                collect_vue_calls_in_stmt(s, out);
            }
        }
        Statement::FunctionDeclaration(f) => {
            if let Some(body) = &f.body {
                for s in &body.statements {
                    collect_vue_calls_in_stmt(s, out);
                }
            }
        }
        Statement::IfStatement(i) => {
            collect_vue_calls_in_stmt(&i.consequent, out);
            if let Some(alt) = &i.alternate {
                collect_vue_calls_in_stmt(alt, out);
            }
        }
        _ => {}
    }
}

trait VueObjSink<'a> {
    fn push_call_obj(&mut self, obj: &'a ObjectExpression<'a>, is_mixin: bool);
    fn component_fn_aliases(&self) -> &FxHashSet<String>;
}

fn collect_vue_calls_in_expr<'a>(expr: &'a Expression<'a>, out: &mut impl VueObjSink<'a>) {
    match unwrap_parens(expr) {
        Expression::CallExpression(call) => {
            if let Some((obj, is_mixin)) =
                extract_vue_call_object(call, out.component_fn_aliases())
            {
                out.push_call_obj(obj, is_mixin);
            }
            collect_vue_calls_in_expr(&call.callee, out);
            for arg in &call.arguments {
                if let Some(e) = arg.as_expression() {
                    collect_vue_calls_in_expr(e, out);
                }
            }
        }
        Expression::ObjectExpression(obj) => {
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        collect_vue_calls_in_expr(&p.value, out);
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        if let Some(body) = &m.value.body {
                            for s in &body.statements {
                                collect_vue_calls_in_stmt(s, out);
                            }
                        }
                    }
                    ObjectPropertyKind::SpreadProperty(s) => {
                        collect_vue_calls_in_expr(&s.argument, out);
                    }
                }
            }
        }
        Expression::NewExpression(n) => {
            if let Expression::Identifier(id) = unwrap_parens(&n.callee)
                && id.name == "Vue"
                && let Some(arg) = n.arguments.first().and_then(Argument::as_expression)
                && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
            {
                out.push_call_obj(obj, false);
            }
        }
        Expression::AssignmentExpression(a) => collect_vue_calls_in_expr(&a.right, out),
        Expression::FunctionExpression(f) => {
            if let Some(body) = &f.body {
                for s in &body.statements {
                    collect_vue_calls_in_stmt(s, out);
                }
            }
        }
        Expression::ArrowFunctionExpression(a) => match &a.body {
            ArrowFunctionBody::FunctionBody(body) => {
                for s in &body.statements {
                    collect_vue_calls_in_stmt(s, out);
                }
            }
            _ => {
                if let Some(e) = a.get_expression() {
                    collect_vue_calls_in_expr(e, out);
                }
            }
        },
        Expression::TSAsExpression(a) => collect_vue_calls_in_expr(&a.expression, out),
        Expression::TSSatisfiesExpression(a) => collect_vue_calls_in_expr(&a.expression, out),
        _ => {}
    }
}

fn extract_vue_call_object<'a>(
    call: &'a CallExpression<'a>,
    component_fn_aliases: &FxHashSet<String>,
) -> Option<(&'a ObjectExpression<'a>, bool)> {
    match unwrap_parens(&call.callee) {
        Expression::Identifier(id)
            if matches!(
                id.name.as_str(),
                "defineComponent" | "defineNuxtComponent" | "createApp"
            ) =>
        {
            let arg = call.arguments.first()?.as_expression()?;
            if let Expression::ObjectExpression(obj) = unwrap_parens(arg) {
                return Some((obj, false));
            }
            None
        }
        Expression::Identifier(id)
            if component_fn_aliases.contains(id.name.as_str()) && call.arguments.len() >= 2 =>
        {
            let arg = call.arguments[1].as_expression()?;
            if let Expression::ObjectExpression(obj) = unwrap_parens(arg) {
                return Some((obj, false));
            }
            None
        }
        Expression::StaticMemberExpression(m) => {
            let prop = m.property.name.as_str();
            if prop == "component" && call.arguments.len() >= 2 {
                let arg = call.arguments[1].as_expression()?;
                if let Expression::ObjectExpression(obj) = unwrap_parens(arg) {
                    return Some((obj, false));
                }
            } else if prop == "extend" {
                let arg = call.arguments.first()?.as_expression()?;
                if let Expression::ObjectExpression(obj) = unwrap_parens(arg) {
                    return Some((obj, false));
                }
            } else if prop == "mixin" {
                let arg = call.arguments.first()?.as_expression()?;
                if let Expression::ObjectExpression(obj) = unwrap_parens(arg) {
                    return Some((obj, true));
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_define_options_objects<'a>(program: &'a Program<'a>) -> Vec<&'a ObjectExpression<'a>> {
    let mut out = Vec::new();
    for stmt in &program.body {
        if let Statement::ExpressionStatement(es) = stmt
            && let Expression::CallExpression(call) = unwrap_parens(&es.expression)
            && let Expression::Identifier(id) = unwrap_parens(&call.callee)
            && id.name == "defineOptions"
            && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
            && let Expression::ObjectExpression(obj) = unwrap_parens(arg)
        {
            out.push(obj.as_ref());
        }
    }
    out
}

fn prop_static_name<'a>(key: &'a PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StaticStringLiteral(lit) => lit.value.as_str(),
        _ => None,
    }
}

fn find_obj_prop<'a>(obj: &'a ObjectExpression<'a>, name: &str) -> Option<&'a ObjectProperty<'a>> {
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop
            && prop_static_name(&p.key) == Some(name)
        {
            return Some(p);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 1. `vue/component-api-style`
// ---------------------------------------------------------------------------

static OPTIONS_API_OPTIONS: Set<&'static str> = phf_set! {
    "mixins", "extends", "data", "computed", "methods", "watch", "provide", "inject",
    "beforeCreate", "created", "beforeMount", "mounted", "beforeUpdate", "updated",
    "activated", "deactivated", "beforeDestroy", "beforeUnmount", "destroyed", "unmounted",
    "render", "renderTracked", "renderTriggered", "errorCaptured", "expose",
};

static COMPOSITION_API_OPTIONS: Set<&'static str> = phf_set! { "setup" };

static COMPOSITION_API_VUE2_OPTIONS: Set<&'static str> = phf_set! {
    "setup", "render", "renderTracked", "renderTriggered",
};

static LIFECYCLE_HOOK_OPTIONS: Set<&'static str> = phf_set! {
    "beforeCreate", "created", "beforeMount", "mounted", "beforeUpdate", "updated",
    "activated", "deactivated", "beforeDestroy", "beforeUnmount", "destroyed", "unmounted",
    "renderTracked", "renderTriggered", "errorCaptured",
};

fn build_allowed_phrase(allows: ComponentApiAllows) -> String {
    let mut phrases = Vec::new();
    if allows.script_setup {
        phrases.push("`<script setup>`");
    }
    if allows.composition {
        phrases.push("Composition API");
    }
    if allows.composition_vue2 {
        phrases.push("Composition API (Vue 2)");
    }
    if allows.options {
        phrases.push("Options API");
    }
    if phrases.len() > 2 {
        let last = phrases.pop().unwrap_or("");
        format!("{} or {last}", phrases.join(", "))
    } else {
        phrases.join(" or ")
    }
}

fn is_prefer_script_setup(allows: ComponentApiAllows) -> bool {
    allows.script_setup && !allows.composition && !allows.composition_vue2 && !allows.options
}

fn build_option_phrase(name: &str) -> String {
    if LIFECYCLE_HOOK_OPTIONS.contains(name) {
        return format!("`{name}` lifecycle hook");
    }
    if matches!(name, "setup" | "render") {
        format!("`{name}` function")
    } else {
        format!("`{name}` option")
    }
}

fn check_component_api_style_obj(
    obj: &ObjectExpression<'_>,
    base: u32,
    allows: ComponentApiAllows,
    out: &mut Vec<Finding>,
) {
    if (allows.composition || allows.composition_vue2) && allows.options {
        return;
    }
    let apis: [(bool, &Set<&'static str>, &'static str); 3] = [
        (allows.composition, &COMPOSITION_API_OPTIONS, "Composition API"),
        (allows.options, &OPTIONS_API_OPTIONS, "Options API"),
        (allows.composition_vue2, &COMPOSITION_API_VUE2_OPTIONS, "Composition API (Vue 2)"),
    ];
    for prop in &obj.properties {
        let key = match prop {
            ObjectPropertyKind::ObjectProperty(p) => &p.key,
            ObjectPropertyKind::MethodProperty(m) => &m.key,
            ObjectPropertyKind::SpreadProperty(_) => continue,
        };
        let Some(name) = prop_static_name(key) else {
            continue;
        };
        let allowed_somewhere = apis.iter().any(|(allow, set, _)| *allow && set.contains(name));
        if allowed_somewhere {
            continue;
        }
        let Some((_, _, disallowed_api)) =
            apis.iter().find(|(allow, set, _)| !*allow && set.contains(name))
        else {
            continue;
        };
        let ks = key.span();
        let message = if is_prefer_script_setup(allows) {
            format!("{disallowed_api} is not allowed in your project. Use `<script setup>` instead.")
        } else {
            format!(
                "{disallowed_api} is not allowed in your project. {} is part of the {disallowed_api}. Use {} instead.",
                build_option_phrase(name),
                build_allowed_phrase(allows)
            )
        };
        out.push(Finding {
            rule: RULE_COMPONENT_API_STYLE,
            message,
            start: base + ks.start,
            end: base + ks.end,
            edits: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// 2. `script/define-macros-order`
// ---------------------------------------------------------------------------

fn is_skip_before_macros(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ImportDeclaration(_)
        | Statement::TSEnumDeclaration(_)
        | Statement::TSInterfaceDeclaration(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSNamespaceDeclaration(_)
        | Statement::TSGlobalDeclaration(_)
        | Statement::TSExternalModuleDeclaration(_)
        | Statement::DebuggerStatement(_)
        | Statement::EmptyStatement(_)
        | Statement::ExportNamedDeclaration(_)
        | Statement::ExportDeclaration(_)
        | Statement::ExportFromDeclaration(_)
        | Statement::ExportAllDeclaration(_) => true,
        Statement::VariableDeclaration(v) => v.declare,
        Statement::FunctionDeclaration(f) => f.declare,
        Statement::ClassDeclaration(c) => c.declare,
        Statement::ExpressionStatement(es) => {
            matches!(
                &es.expression,
                Expression::StringLiteral(s) if s.value.as_str() == Some("use strict")
            )
        }
        _ => false,
    }
}

fn find_macro_name_in_stmt<'a>(stmt: &'a Statement<'a>, allowed: &FxHashSet<&str>) -> Option<String> {
    fn check_expr(expr: &Expression<'_>, allowed: &FxHashSet<&str>) -> Option<String> {
        let Expression::CallExpression(call) = unwrap_parens(expr) else {
            return None;
        };
        let Expression::Identifier(id) = unwrap_parens(&call.callee) else {
            return None;
        };
        let name = id.name.as_str();
        if name == "withDefaults"
            && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
        {
            return check_expr(first, allowed);
        }
        if allowed.contains(name) { Some(name.to_string()) } else { None }
    }

    match stmt {
        Statement::ExpressionStatement(es) => check_expr(&es.expression, allowed),
        Statement::VariableDeclaration(v) => {
            for d in &v.declarations {
                if let Some(init) = &d.init
                    && let Some(name) = check_expr(init, allowed)
                {
                    return Some(name);
                }
            }
            None
        }
        _ => None,
    }
}

fn check_define_macros_order(
    program: &Program<'_>,
    script_src: &str,
    base: u32,
    opts: &DefineMacrosOrderOptions,
    out: &mut Vec<Finding>,
) {
    let mut allowed: FxHashSet<&str> = opts.order.iter().map(String::as_str).collect();
    if opts.define_expose_last {
        allowed.insert("defineExpose");
    }

    let mut macros_nodes: FxHashMap<String, Vec<usize>> = FxHashMap::default();
    let mut define_expose_idx: Option<usize> = None;

    for (idx, stmt) in program.body.iter().enumerate() {
        let Some(name) = find_macro_name_in_stmt(stmt, &allowed) else {
            continue;
        };
        if name == "defineExpose" && opts.define_expose_last {
            define_expose_idx = Some(idx);
        } else {
            macros_nodes.entry(name).or_default().push(idx);
        }
    }

    if opts.define_expose_last
        && let Some(expose_idx) = define_expose_idx
        && expose_idx + 1 < program.body.len()
    {
        let span = program.body[expose_idx].span();
        out.push(Finding {
            rule: RULE_DEFINE_MACROS_ORDER,
            message: "`defineExpose` should be the last statement in `<script setup>`.".to_string(),
            start: base + span.start,
            end: base + span.end,
            edits: Vec::new(),
        });
    }

    let Some(first_stmt_idx) = program.body.iter().position(|s| !is_skip_before_macros(s)) else {
        return;
    };

    let mut ordered_list: Vec<(&str, usize)> = Vec::new();
    for name in &opts.order {
        if let Some(indices) = macros_nodes.get(name.as_str()) {
            for &idx in indices {
                ordered_list.push((name.as_str(), idx));
            }
        }
    }

    for (pos, &(macro_name, stmt_idx)) in ordered_list.iter().enumerate() {
        let target_idx = first_stmt_idx + pos;
        if target_idx >= program.body.len() {
            break;
        }
        if stmt_idx != target_idx {
            let mut move_indices: Vec<usize> =
                ordered_list[pos..].iter().map(|&(_, idx)| idx).collect();
            if let Some(cut) = move_indices.iter().position(|&idx| idx == target_idx) {
                move_indices.truncate(cut);
            }
            let before_macro = opts.order.iter().find(|m| {
                macros_nodes.get(m.as_str()).is_some_and(|v| v.contains(&target_idx))
            });
            let message = if let Some(before) = before_macro {
                format!("{macro_name} should be above {before}.")
            } else {
                format!(
                    "{macro_name} should be placed at the top of `<script setup>` (after any potential import statements or type definitions)."
                )
            };
            let report_span = program.body[move_indices[0]].span();
            let edits =
                build_move_macros_edits(program, script_src, base, &move_indices, target_idx);
            out.push(Finding {
                rule: RULE_DEFINE_MACROS_ORDER,
                message,
                start: base + report_span.start,
                end: base + report_span.end,
                edits,
            });
            return;
        }
    }
}

fn line_start_offset(src: &str, offset: usize) -> usize {
    src[..offset].rfind('\n').map_or(0, |nl| nl + 1)
}

fn same_line(src: &str, a: usize, b: usize) -> bool {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    !src[lo..hi].contains('\n')
}

/// First token or comment start strictly after `prev_end` and up to `stmt_start`.
fn first_token_or_comment_after(program: &Program<'_>, prev_end: usize, stmt_start: usize) -> usize {
    let mut best = stmt_start;
    for comment in &program.comments {
        let cs = comment.span.start as usize;
        if cs >= prev_end && cs < best {
            best = cs;
        }
    }
    best
}

fn build_move_macros_edits(
    program: &Program<'_>,
    script_src: &str,
    base: u32,
    move_indices: &[usize],
    target_idx: usize,
) -> Vec<Edit> {
    if move_indices.is_empty() {
        return Vec::new();
    }

    let target_span = program.body[target_idx].span();
    let before_target_end =
        if target_idx > 0 { program.body[target_idx - 1].span().end as usize } else { 0 };
    let target_comment_start =
        first_token_or_comment_after(program, before_target_end, target_span.start as usize);

    // `after_text` mirrors ESLint's `sourceCode.text.slice(target.range[1], afterTargetComment.range[0])`.
    let after_target_start = if let Some(next) = program.body.get(target_idx + 1) {
        first_token_or_comment_after(program, target_span.end as usize, next.span().start as usize)
    } else {
        script_src.len()
    };
    let after_text = &script_src[target_span.end as usize..after_target_start];

    let mut insert_buf = String::new();
    let mut remove_ranges: Vec<(u32, u32)> = Vec::new();

    for &idx in move_indices {
        let span = program.body[idx].span();
        let prev_end = if idx > 0 { program.body[idx - 1].span().end as usize } else { 0 };
        let node_comment_start =
            first_token_or_comment_after(program, prev_end, span.start as usize);

        let next_comment_start = if let Some(next) = program.body.get(idx + 1) {
            first_token_or_comment_after(program, span.end as usize, next.span().start as usize)
        } else {
            // Trailing comment or end of script block (</script>).
            first_token_or_comment_after(program, span.end as usize, script_src.len())
        };

        let cut_start = if prev_end > 0 && same_line(script_src, prev_end, node_comment_start) {
            prev_end
        } else {
            line_start_offset(script_src, node_comment_start)
        };
        let cut_end = if same_line(script_src, span.end as usize, next_comment_start) {
            span.end as usize
        } else {
            line_start_offset(script_src, next_comment_start)
        };

        let text_node = &script_src[node_comment_start..span.end as usize];
        let needs_semi = !text_node.ends_with(';') && !after_text.contains('\n');
        insert_buf.push_str(text_node);
        insert_buf.push_str(after_text);
        if needs_semi {
            insert_buf.push(';');
        }

        remove_ranges.push((
            base + u32::try_from(cut_start).unwrap_or(0),
            base + u32::try_from(cut_end).unwrap_or(0),
        ));
    }

    let insert_pos = base + u32::try_from(target_comment_start).unwrap_or(0);
    let mut edits = vec![Edit { start: insert_pos, end: insert_pos, text: insert_buf }];
    for (s, e) in remove_ranges {
        edits.push(Edit { start: s, end: e, text: String::new() });
    }
    edits
}

// ---------------------------------------------------------------------------
// 3. `script/order-in-components`
// ---------------------------------------------------------------------------

fn check_order_in_components_obj(
    obj: &ObjectExpression<'_>,
    script_src: &str,
    full_src: &str,
    base: u32,
    opts: &OrderInComponentsOptions,
    out: &mut Vec<Finding>,
) {
    struct Entry<'a> {
        prop_idx: usize,
        span: Span,
        name: &'a str,
        order_pos: usize,
    }

    let mut props: Vec<Entry<'_>> = Vec::new();
    for (idx, prop) in obj.properties.iter().enumerate() {
        let (key, span) = match prop {
            ObjectPropertyKind::ObjectProperty(p) => (&p.key, p.span),
            ObjectPropertyKind::MethodProperty(m) => (&m.key, m.span),
            ObjectPropertyKind::SpreadProperty(_) => continue,
        };
        let name = prop_static_name(key).or_else(|| match key {
            PropertyKey::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        });
        let Some(name) = name else {
            continue;
        };
        if let Some(&order_pos) = opts.order_map.get(name) {
            props.push(Entry { prop_idx: idx, span, name, order_pos });
        }
    }

    for (i, curr) in props.iter().enumerate() {
        let mut first_unordered: Option<&Entry<'_>> = None;
        for above in &props[..i] {
            if above.order_pos > curr.order_pos {
                match first_unordered {
                    None => first_unordered = Some(above),
                    Some(best) if above.order_pos < best.order_pos => first_unordered = Some(above),
                    _ => {}
                }
            }
        }
        let Some(first) = first_unordered else {
            continue;
        };

        let first_abs_start = (base + first.span.start) as usize;
        let line = full_src[..first_abs_start.min(full_src.len())]
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            + 1;

        let has_side_effects = obj.properties[first.prop_idx..=curr.prop_idx]
            .iter()
            .any(|p| !is_side_effect_free_prop(p));

        let edits = if has_side_effects {
            Vec::new()
        } else {
            build_reorder_prop_edits(obj, script_src, base, curr.prop_idx, first.prop_idx)
        };

        out.push(Finding {
            rule: RULE_ORDER_IN_COMPONENTS,
            message: format!(
                "The \"{}\" property should be above the \"{}\" property on line {line}.",
                curr.name, first.name
            ),
            start: base + curr.span.start,
            end: base + curr.span.end,
            edits,
        });
    }
}

fn is_side_effect_free_prop(prop: &ObjectPropertyKind<'_>) -> bool {
    match prop {
        ObjectPropertyKind::ObjectProperty(p) => {
            (!p.key.is_computed() || is_side_effect_free_key(&p.key))
                && is_side_effect_free_expr(&p.value)
        }
        ObjectPropertyKind::MethodProperty(m) => {
            !m.key.is_computed() || is_side_effect_free_key(&m.key)
        }
        ObjectPropertyKind::SpreadProperty(s) => is_side_effect_free_expr(&s.argument),
    }
}

fn is_side_effect_free_key(key: &PropertyKey<'_>) -> bool {
    match key {
        PropertyKey::StaticIdentifier(_)
        | PropertyKey::StaticStringLiteral(_)
        | PropertyKey::StaticNumericLiteral(_)
        | PropertyKey::StaticBigIntLiteral(_) => true,
        _ => key.as_expression().is_some_and(is_side_effect_free_expr),
    }
}

fn is_side_effect_free_expr(expr: &Expression<'_>) -> bool {
    match unwrap_parens(expr) {
        Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::Identifier(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::TSAsExpression(_) => true,
        Expression::ObjectExpression(o) => o.properties.iter().all(is_side_effect_free_prop),
        Expression::ArrayExpression(a) => a.elements.iter().all(|el| match el {
            oxc_ast::ast::ArrayExpressionElement::SpreadElement(s) => {
                is_side_effect_free_expr(&s.argument)
            }
            oxc_ast::ast::ArrayExpressionElement::Elision(_) => true,
            _ => el.as_expression().is_some_and(is_side_effect_free_expr),
        }),
        Expression::UnaryExpression(u) => {
            matches!(
                u.operator,
                UnaryOperator::LogicalNot
                    | UnaryOperator::BitwiseNot
                    | UnaryOperator::UnaryPlus
                    | UnaryOperator::UnaryNegation
                    | UnaryOperator::Typeof
            ) && is_side_effect_free_expr(&u.argument)
        }
        Expression::BinaryExpression(b) => {
            matches!(
                b.operator,
                BinaryOperator::Addition
                    | BinaryOperator::Subtraction
                    | BinaryOperator::Multiplication
                    | BinaryOperator::Division
                    | BinaryOperator::Remainder
                    | BinaryOperator::Exponential
                    | BinaryOperator::BitwiseAnd
                    | BinaryOperator::BitwiseOR
                    | BinaryOperator::BitwiseXOR
                    | BinaryOperator::ShiftLeft
                    | BinaryOperator::ShiftRight
                    | BinaryOperator::ShiftRightZeroFill
                    | BinaryOperator::Equality
                    | BinaryOperator::Inequality
                    | BinaryOperator::StrictEquality
                    | BinaryOperator::StrictInequality
                    | BinaryOperator::LessThan
                    | BinaryOperator::LessEqualThan
                    | BinaryOperator::GreaterThan
                    | BinaryOperator::GreaterEqualThan
                    | BinaryOperator::In
                    | BinaryOperator::Instanceof
            ) && is_side_effect_free_expr(&b.left)
                && is_side_effect_free_expr(&b.right)
        }
        Expression::LogicalExpression(l) => {
            is_side_effect_free_expr(&l.left) && is_side_effect_free_expr(&l.right)
        }
        Expression::StaticMemberExpression(m) => is_side_effect_free_expr(&m.object),
        Expression::ComputedMemberExpression(m) => {
            is_side_effect_free_expr(&m.object) && is_side_effect_free_expr(&m.expression)
        }
        Expression::ConditionalExpression(c) => {
            is_side_effect_free_expr(&c.test)
                && is_side_effect_free_expr(&c.consequent)
                && is_side_effect_free_expr(&c.alternate)
        }
        Expression::TemplateLiteral(t) => t.expressions.iter().all(is_side_effect_free_expr),
        Expression::ChainExpression(c) => match &c.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                is_side_effect_free_expr(&m.object)
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(m) => {
                is_side_effect_free_expr(&m.object) && is_side_effect_free_expr(&m.expression)
            }
            _ => false,
        },
        _ => false,
    }
}

fn find_token_after_comma(src: &str, after: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = after;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b',' {
            return Some(i + 1);
        }
        return None;
    }
    None
}

fn find_prev_token_end_and_start(src: &str, obj_start: usize, before: usize) -> (usize, usize) {
    let bytes = src.as_bytes();
    let mut i = before;
    while i > obj_start {
        i -= 1;
        if bytes[i].is_ascii_whitespace() {
            continue;
        }
        if bytes[i] == b',' || bytes[i] == b'{' {
            return (i, i + 1);
        }
        // Skip line/block comments conservatively by returning right after previous property.
        return (i, i + 1);
    }
    (obj_start, obj_start + 1)
}

fn build_reorder_prop_edits(
    obj: &ObjectExpression<'_>,
    script_src: &str,
    base: u32,
    curr_idx: usize,
    first_idx: usize,
) -> Vec<Edit> {
    let curr_span = obj.properties[curr_idx].span();
    let after_comma = find_token_after_comma(script_src, curr_span.end as usize);
    let prev_end = if curr_idx > 0 {
        obj.properties[curr_idx - 1].span().end as usize
    } else {
        obj.span.start as usize
    };
    let (before_tok_start, before_tok_end) = if curr_idx > 0 {
        if let Some(comma_end) = find_token_after_comma(script_src, prev_end) {
            (comma_end - 1, comma_end)
        } else {
            find_prev_token_end_and_start(script_src, obj.span.start as usize, curr_span.start as usize)
        }
    } else {
        (obj.span.start as usize, obj.span.start as usize + 1)
    };

    let code_start = before_tok_end;
    let code_end = after_comma.unwrap_or(curr_span.end as usize);
    let remove_start = if after_comma.is_some() { code_start } else { before_tok_start };

    let mut prop_code = script_src[code_start..code_end].to_string();
    if after_comma.is_none() {
        prop_code.push(',');
    }

    let insert_pos = if first_idx == 0 {
        obj.span.start as usize + 1
    } else {
        let prev_first_end = obj.properties[first_idx - 1].span().end as usize;
        find_token_after_comma(script_src, prev_first_end).unwrap_or(prev_first_end)
    };

    vec![
        Edit {
            start: base + u32::try_from(insert_pos).unwrap_or(0),
            end: base + u32::try_from(insert_pos).unwrap_or(0),
            text: prop_code,
        },
        Edit {
            start: base + u32::try_from(remove_start).unwrap_or(0),
            end: base + u32::try_from(code_end).unwrap_or(0),
            text: String::new(),
        },
    ]
}

// ---------------------------------------------------------------------------
// 4. `vue/match-component-file-name`
// ---------------------------------------------------------------------------

struct MatchFileNameState {
    stem: String,
    should_match_case: bool,
    component_count: usize,
    pending: Vec<Finding>,
}

impl MatchFileNameState {
    fn new(filename: &str, opts: &MatchComponentFileNameOptions) -> Option<Self> {
        let path = Path::new(filename);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !opts.extensions.iter().any(|allowed| allowed == ext) {
            return None;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        Some(Self {
            stem,
            should_match_case: opts.should_match_case,
            component_count: 0,
            pending: Vec::new(),
        })
    }

    fn matches(&self, name: &str) -> bool {
        if self.should_match_case {
            name == self.stem
        } else {
            pascal_case(name) == self.stem || kebab_case(name) == self.stem
        }
    }

    fn check_string_expr(&mut self, expr: &Expression<'_>, base: u32) {
        let (name, span) = match unwrap_parens(expr) {
            Expression::StringLiteral(s) => (s.value.as_str(), s.span),
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                (t.quasis.first().and_then(|q| q.value.cooked.as_ref().and_then(|c| c.as_str())), t.span)
            }
            _ => return,
        };
        let Some(name) = name else {
            return;
        };
        if !self.matches(name) {
            self.pending.push(Finding {
                rule: RULE_MATCH_COMPONENT_FILE_NAME,
                message: format!(
                    "Component name `{name}` should match file name `{}`.",
                    self.stem
                ),
                start: base + span.start,
                end: base + span.end,
                edits: Vec::new(),
            });
        }
    }

    fn flush(self, out: &mut Vec<Finding>) {
        if self.component_count <= 1 {
            out.extend(self.pending);
        }
    }
}

fn check_call_vue_component_names(
    program: &Program<'_>,
    base: u32,
    state: &mut MatchFileNameState,
) {
    struct Visitor<'a> {
        base: u32,
        state: &'a mut MatchFileNameState,
    }
    impl<'a> Visit<'a> for Visitor<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::StaticMemberExpression(m) = unwrap_parens(&call.callee)
                && m.property.name == "component"
                && call.arguments.len() == 2
                && let Some(first) = call.arguments[0].as_expression()
            {
                self.state.check_string_expr(first, self.base);
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut visitor = Visitor { base, state };
    visitor.visit_program(program);
}

// ---------------------------------------------------------------------------
// 5. `vue/require-expose`
// ---------------------------------------------------------------------------

fn check_require_expose_obj(obj: &ObjectExpression<'_>, base: u32, out: &mut Vec<Finding>) {
    for prop in &obj.properties {
        match prop {
            ObjectPropertyKind::ObjectProperty(p)
                if !p.key.is_computed() && prop_static_name(&p.key) == Some("expose") =>
            {
                return;
            }
            ObjectPropertyKind::MethodProperty(m)
                if !m.key.is_computed() && prop_static_name(&m.key) == Some("expose") =>
            {
                return;
            }
            _ => {}
        }
    }

    // Check `setup(props, ctx)` for `expose()` / `ctx.expose()` calls or returning a render function.
    for prop in &obj.properties {
        let (is_setup, func_body, arrow_expr, params) = match prop {
            ObjectPropertyKind::MethodProperty(m) if prop_static_name(&m.key) == Some("setup") => {
                (true, m.value.body.as_deref(), None, &m.value.params)
            }
            ObjectPropertyKind::ObjectProperty(p) if prop_static_name(&p.key) == Some("setup") => {
                match unwrap_parens(&p.value) {
                    Expression::FunctionExpression(f) => {
                        (true, f.body.as_deref(), None, &f.params)
                    }
                    Expression::ArrowFunctionExpression(a) => match &a.body {
                        ArrowFunctionBody::FunctionBody(b) => (true, Some(b.as_ref()), None, &a.params),
                        _ => (true, None, a.get_expression(), &a.params),
                    },
                    _ => continue,
                }
            }
            _ => continue,
        };
        if !is_setup {
            continue;
        }
        if let Some(expr) = arrow_expr
            && is_render_fn_expr(expr, &FxHashSet::default())
        {
            return;
        }
        let mut expose_fn_name: Option<&str> = None;
        let mut ctx_obj_name: Option<&str> = None;
        if let Some(second) = params.items.get(1) {
            let pat = match &second.pattern {
                BindingPattern::AssignmentPattern(a) => &a.left,
                other => other,
            };
            match pat {
                BindingPattern::BindingIdentifier(id) => {
                    ctx_obj_name = Some(id.name.as_str());
                }
                BindingPattern::ObjectPattern(op) => {
                    for bp in &op.properties {
                        if prop_static_name(&bp.key) == Some("expose")
                            && let BindingPattern::BindingIdentifier(id) = &bp.value
                        {
                            expose_fn_name = Some(id.name.as_str());
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(body) = func_body
            && setup_calls_expose_or_returns_render(body, expose_fn_name, ctx_obj_name)
        {
            return;
        }
    }

    out.push(Finding {
        rule: RULE_REQUIRE_EXPOSE,
        message: "The public properties of the component must be explicitly declared using `expose`. If the component does not have public properties, declare it empty.".to_string(),
        start: base + obj.span.start,
        end: base + obj.span.end,
        edits: Vec::new(),
    });
}

fn is_render_fn_expr(expr: &Expression<'_>, fn_names: &FxHashSet<String>) -> bool {
    match unwrap_parens(expr) {
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
        Expression::Identifier(id) => fn_names.contains(id.name.as_str()),
        _ => false,
    }
}

fn setup_calls_expose_or_returns_render(
    body: &oxc_ast::ast::FunctionBody<'_>,
    expose_fn_name: Option<&str>,
    ctx_obj_name: Option<&str>,
) -> bool {
    struct SetupCheck<'a> {
        expose_fn_name: Option<&'a str>,
        ctx_obj_name: Option<&'a str>,
        fn_names: &'a FxHashSet<String>,
        depth: usize,
        found: bool,
    }

    impl<'a> Visit<'a> for SetupCheck<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if self.found {
                return;
            }
            match unwrap_parens(&call.callee) {
                Expression::Identifier(id) if self.expose_fn_name == Some(id.name.as_str()) => {
                    self.found = true;
                    return;
                }
                Expression::StaticMemberExpression(m)
                    if m.property.name == "expose"
                        && let Expression::Identifier(obj_id) = unwrap_parens(&m.object)
                        && self.ctx_obj_name == Some(obj_id.name.as_str()) =>
                {
                    self.found = true;
                    return;
                }
                _ => {}
            }
            walk::walk_call_expression(self, call);
        }

        fn visit_return_statement(&mut self, ret: &oxc_ast::ast::ReturnStatement<'a>) {
            if self.depth == 0
                && let Some(arg) = &ret.argument
                && is_render_fn_expr(arg, self.fn_names)
            {
                self.found = true;
                return;
            }
            walk::walk_return_statement(self, ret);
        }

        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            self.depth += 1;
            walk::walk_function(self, f, flags);
            self.depth -= 1;
        }

        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.depth += 1;
            walk::walk_arrow_function_expression(self, f);
            self.depth -= 1;
        }
    }

    let mut fn_names = FxHashSet::default();
    for stmt in &body.statements {
        match stmt {
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    fn_names.insert(id.name.as_str().to_string());
                }
            }
            Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &d.id
                        && let Some(init) = &d.init
                        && is_render_fn_expr(init, &fn_names)
                    {
                        fn_names.insert(id.name.as_str().to_string());
                    }
                }
            }
            _ => {}
        }
    }

    let mut checker = SetupCheck {
        expose_fn_name,
        ctx_obj_name,
        fn_names: &fn_names,
        depth: 0,
        found: false,
    };
    checker.visit_function_body(body);
    checker.found
}

// ---------------------------------------------------------------------------
// 6. `vue/sort-keys`
// ---------------------------------------------------------------------------

fn check_sort_keys(
    program: &Program<'_>,
    script_src: &str,
    base: u32,
    vue_obj_spans: &FxHashSet<Span>,
    opts: &SortKeysOptions,
    out: &mut Vec<Finding>,
) {
    #[derive(Clone, Default)]
    struct VueState {
        is_vue_object: bool,
        within: bool,
        prop_name: String,
        chain_level: usize,
        ignore: bool,
        current_prop_name: Option<String>,
        current_prop_value_span: Option<Span>,
    }

    struct SortKeysVisitor<'a> {
        src: &'a str,
        base: u32,
        vue_obj_spans: &'a FxHashSet<Span>,
        opts: &'a SortKeysOptions,
        out: &'a mut Vec<Finding>,
        stack: Vec<VueState>,
    }

    impl<'a> Visit<'a> for SortKeysVisitor<'_> {
        fn visit_object_expression(&mut self, obj: &ObjectExpression<'a>) {
            let is_vue = self.vue_obj_spans.contains(&obj.span);
            let mut state = VueState::default();
            if is_vue {
                state.is_vue_object = true;
                state.within = true;
                state.ignore = true;
            } else if let Some(upper) = self.stack.last()
                && upper.within
                && upper.current_prop_value_span == Some(obj.span)
            {
                let (prop_name, chain_level) = if upper.is_vue_object {
                    (upper.current_prop_name.clone().unwrap_or_default(), 1)
                } else {
                    (upper.prop_name.clone(), upper.chain_level + 1)
                };
                state.within = true;
                state.prop_name.clone_from(&prop_name);
                state.chain_level = chain_level;
                if (chain_level == 1 && self.opts.ignore_children_of.contains(&prop_name))
                    || (chain_level == 2 && self.opts.ignore_grandchildren_of.contains(&prop_name))
                {
                    state.ignore = true;
                }
            }

            let num_keys = obj.properties.len();
            let mut prev_name: Option<String> = None;
            let mut prev_end: Option<u32> = None;
            let mut prev_blank_line = false;

            self.stack.push(state);
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::SpreadProperty(s) => {
                        prev_name = None;
                        prev_end = Some(s.span.end);
                        prev_blank_line = false;
                        self.visit_expression(&s.argument);
                    }
                    ObjectPropertyKind::ObjectProperty(p) => {
                        let key_name = sort_keys_prop_name(&p.key);
                        if let Some(top) = self.stack.last_mut() {
                            top.current_prop_name = prop_static_name(&p.key).map(str::to_string);
                            top.current_prop_value_span = Some(unwrap_parens(&p.value).span());
                        }
                        if !self.stack.last().is_some_and(|s| s.ignore) {
                            let blank_between = prev_blank_line
                                || prev_end.is_some_and(|pe| {
                                    has_blank_line_between(self.src, pe as usize, p.span.start as usize)
                                });
                            prev_end = Some(p.span.end);
                            if self.opts.allow_line_separated_groups && blank_between {
                                prev_blank_line = key_name.is_none();
                                prev_name = key_name;
                            } else {
                                if let (Some(prev), Some(curr)) = (&prev_name, &key_name)
                                    && num_keys >= self.opts.min_keys
                                    && !sort_keys_valid_order(prev, curr, self.opts)
                                {
                                    let ks = p.key.span();
                                    self.out.push(Finding {
                                        rule: RULE_SORT_KEYS,
                                        message: format!(
                                            "Expected object keys to be in {}{}{}ending order. '{curr}' should be before '{prev}'.",
                                            if self.opts.natural { "natural " } else { "" },
                                            if self.opts.case_sensitive { "" } else { "insensitive " },
                                            if self.opts.order == SortOrder::Asc { "asc" } else { "desc" }
                                        ),
                                        start: self.base + ks.start,
                                        end: self.base + ks.end,
                                        edits: Vec::new(),
                                    });
                                }
                                if let Some(curr) = key_name {
                                    prev_name = Some(curr);
                                }
                            }
                        }
                        walk::walk_object_property(self, p);
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        let key_name = sort_keys_prop_name(&m.key);
                        if let Some(top) = self.stack.last_mut() {
                            top.current_prop_name = prop_static_name(&m.key).map(str::to_string);
                            top.current_prop_value_span = None;
                        }
                        if !self.stack.last().is_some_and(|s| s.ignore) {
                            let blank_between = prev_blank_line
                                || prev_end.is_some_and(|pe| {
                                    has_blank_line_between(self.src, pe as usize, m.span.start as usize)
                                });
                            prev_end = Some(m.span.end);
                            if self.opts.allow_line_separated_groups && blank_between {
                                prev_blank_line = key_name.is_none();
                                prev_name = key_name;
                            } else {
                                if let (Some(prev), Some(curr)) = (&prev_name, &key_name)
                                    && num_keys >= self.opts.min_keys
                                    && !sort_keys_valid_order(prev, curr, self.opts)
                                {
                                    let ks = m.key.span();
                                    self.out.push(Finding {
                                        rule: RULE_SORT_KEYS,
                                        message: format!(
                                            "Expected object keys to be in {}{}{}ending order. '{curr}' should be before '{prev}'.",
                                            if self.opts.natural { "natural " } else { "" },
                                            if self.opts.case_sensitive { "" } else { "insensitive " },
                                            if self.opts.order == SortOrder::Asc { "asc" } else { "desc" }
                                        ),
                                        start: self.base + ks.start,
                                        end: self.base + ks.end,
                                        edits: Vec::new(),
                                    });
                                }
                                if let Some(curr) = key_name {
                                    prev_name = Some(curr);
                                }
                            }
                        }
                        walk::walk_object_method_property(self, m);
                    }
                }
            }
            self.stack.pop();
        }
    }

    let mut visitor = SortKeysVisitor {
        src: script_src,
        base,
        vue_obj_spans,
        opts,
        out,
        stack: Vec::new(),
    };
    visitor.visit_program(program);
}

fn sort_keys_prop_name(key: &PropertyKey<'_>) -> Option<String> {
    if let Some(name) = key.static_name() {
        return name.as_str().map(str::to_string);
    }
    if let PropertyKey::Identifier(id) = key {
        return Some(id.name.as_str().to_string());
    }
    None
}

fn has_blank_line_between(src: &str, start: usize, end: usize) -> bool {
    if start >= end || end > src.len() {
        return false;
    }
    let slice = &src[start..end];
    let mut nl_count = 0usize;
    for line in slice.split('\n') {
        if line.trim().is_empty() {
            nl_count += 1;
            if nl_count >= 2 {
                return true;
            }
        } else {
            nl_count = 0;
        }
    }
    slice.contains("\n\n") || slice.contains("\r\n\r\n")
}

fn sort_keys_valid_order(a: &str, b: &str, opts: &SortKeysOptions) -> bool {
    let cmp = |x: &str, y: &str| {
        if opts.natural {
            natural_compare(x, y) <= std::cmp::Ordering::Equal
        } else {
            x <= y
        }
    };
    let (lhs, rhs) = if opts.order == SortOrder::Asc { (a, b) } else { (b, a) };
    if opts.case_sensitive {
        cmp(lhs, rhs)
    } else {
        cmp(&lhs.cow_to_lowercase(), &rhs.cow_to_lowercase())
    }
}

fn natural_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0, 0);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let ai = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let bj = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_num = &a[ai..i].trim_start_matches('0');
            let b_num = &b[bj..j].trim_start_matches('0');
            let ord = a_num.len().cmp(&b_num.len()).then_with(|| a_num.cmp(b_num));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].cmp(&bb[j]);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn script_source_type(lang: Option<&str>) -> SourceType {
    match lang {
        Some("ts") => SourceType::ts(),
        Some("tsx") => SourceType::tsx(),
        Some("jsx") => SourceType::jsx(),
        _ => SourceType::mjs(),
    }
}
