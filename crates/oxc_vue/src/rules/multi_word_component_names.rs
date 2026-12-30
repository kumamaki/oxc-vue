//! `vue/multi-word-component-names` — require component names to be always multi-word.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, ExportDefaultDeclarationKind, Expression, ObjectExpression,
    ObjectPropertyKind, PropertyKey, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType};
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Finding,
    casing::{is_pascal_case, kebab_case},
    expr::{script_source_type, unwrap_parens},
    sfc::SfcDocument,
    tags::VUE_BUILTIN_COMPONENTS,
};

pub const RULE_NAME: &str = "vue/multi-word-component-names";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawOptions {
    ignores: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MultiWordComponentNamesOptions {
    ignores: FxHashSet<String>,
}

impl Default for MultiWordComponentNamesOptions {
    fn default() -> Self {
        let mut ignores = FxHashSet::default();
        ignores.insert("App".to_string());
        ignores.insert("app".to_string());
        Self { ignores }
    }
}

impl MultiWordComponentNamesOptions {
    /// Parse ESLint options `[{ ignores?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        let mut opts = Self::default();
        if raw.is_empty() {
            return Ok(opts);
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        for ignore in parsed.ignores {
            if is_pascal_case(&ignore) {
                opts.ignores.insert(kebab_case(&ignore));
            }
            opts.ignores.insert(ignore);
        }
        Ok(opts)
    }

    fn is_valid_name(&self, name: &str) -> bool {
        self.ignores.contains(name)
            || VUE_BUILTIN_COMPONENTS.contains(name)
            || kebab_case(name).split('-').count() > 1
    }
}

pub fn check_sfc(
    doc: &SfcDocument<'_>,
    filename: &str,
    options: &MultiWordComponentNamesOptions,
    out: &mut Vec<Finding>,
) {
    let mut has_vue = false;
    let mut has_name = false;
    let mut has_non_empty_script = false;

    for script in &doc.scripts {
        if script.setup {
            has_vue = true;
        }
        let source_type = script_source_type(script.lang);
        let res = inspect_script(
            script.content,
            script.content_span.start,
            source_type,
            script.setup,
            options,
            out,
        );
        has_vue |= res.has_vue;
        has_name |= res.has_name;
        has_non_empty_script |= res.has_statements;
    }

    if !has_name && (has_vue || !has_non_empty_script) {
        check_filename(filename, options, out);
    }
}

pub fn check_module(
    source: &str,
    filename: &str,
    options: &MultiWordComponentNamesOptions,
    out: &mut Vec<Finding>,
) {
    let source_type = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::ts());
    inspect_script(source, 0, source_type, false, options, out);
}

struct ScriptCheckResult {
    has_vue: bool,
    has_name: bool,
    has_statements: bool,
}

fn inspect_script(
    code: &str,
    offset: u32,
    source_type: SourceType,
    is_setup: bool,
    options: &MultiWordComponentNamesOptions,
    out: &mut Vec<Finding>,
) -> ScriptCheckResult {
    let allocator = Allocator::default();
    let parsed = Source::from_str(code, source_type, &allocator).parse();
    let has_statements = !parsed.program.body.is_empty();

    let mut visitor = ScriptVisitor {
        offset,
        is_setup,
        options,
        out,
        has_vue: is_setup,
        has_name: false,
    };

    for stmt in &parsed.program.body {
        if let Statement::ExportDefaultDeclaration(export_default) = stmt
            && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &export_default.declaration
        {
            visitor.has_vue = true;
            visitor.check_object_name(obj);
        }
    }

    visitor.visit_program(&parsed.program);

    ScriptCheckResult {
        has_vue: visitor.has_vue,
        has_name: visitor.has_name,
        has_statements,
    }
}

struct ScriptVisitor<'a> {
    offset: u32,
    is_setup: bool,
    options: &'a MultiWordComponentNamesOptions,
    out: &'a mut Vec<Finding>,
    has_vue: bool,
    has_name: bool,
}

impl ScriptVisitor<'_> {
    fn check_object_name(&mut self, obj: &ObjectExpression<'_>) {
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            let is_name_key = match &p.key {
                PropertyKey::StaticIdentifier(id) => id.name == "name",
                PropertyKey::StaticStringLiteral(lit) => lit.value.as_str() == Some("name"),
                _ => false,
            };
            if is_name_key {
                self.has_name = true;
                self.validate_name_expr(&p.value);
            }
        }
    }

    fn validate_name_expr(&mut self, expr: &Expression<'_>) {
        let expr = unwrap_parens(expr);
        let value = match expr {
            Expression::StringLiteral(lit) => lit.value.as_str().map(str::to_string),
            Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => tpl
                .quasis
                .first()
                .and_then(|q| q.value.cooked.as_ref())
                .and_then(|c| c.as_str())
                .map(str::to_string),
            _ => None,
        };
        let Some(component_name) = value else {
            return;
        };
        if self.options.is_valid_name(&component_name) {
            return;
        }
        let span = expr.span();
        self.out.push(Finding {
            rule: RULE_NAME,
            message: format!("Component name \"{component_name}\" should always be multi-word."),
            start: self.offset + span.start,
            end: self.offset + span.end,
            edits: Vec::new(),
        });
    }
}

impl<'a> Visit<'a> for ScriptVisitor<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `app.component('Foo', { ... })` or `Vue.component('Foo', { ... })`
        if let Expression::StaticMemberExpression(member) = &call.callee
            && member.property.name == "component"
            && call.arguments.len() == 2
        {
            self.has_vue = true;
            self.has_name = true;
            if let Some(arg_expr) = call.arguments[0].as_expression() {
                self.validate_name_expr(arg_expr);
            }
            if let Some(Argument::ObjectExpression(obj)) = call.arguments.get(1) {
                self.check_object_name(obj);
            }
        }

        // `defineComponent({ name: 'Foo' })`, `defineNuxtComponent(...)`, `Vue.extend(...)`
        if is_vue_component_wrapper_call(call)
            && let Some(Argument::ObjectExpression(obj)) = call.arguments.first()
        {
            self.has_vue = true;
            self.check_object_name(obj);
        }

        // `defineOptions({ name: 'Foo' })` in `<script setup>`
        if self.is_setup
            && let Expression::Identifier(id) = &call.callee
            && id.name == "defineOptions"
            && let Some(Argument::ObjectExpression(obj)) = call.arguments.first()
        {
            self.check_object_name(obj);
        }

        walk::walk_call_expression(self, call);
    }
}

fn is_vue_component_wrapper_call(call: &CallExpression<'_>) -> bool {
    match &call.callee {
        Expression::Identifier(id) => {
            matches!(id.name.as_str(), "defineComponent" | "defineNuxtComponent")
        }
        Expression::StaticMemberExpression(member) => member.property.name == "extend",
        _ => false,
    }
}

fn check_filename(
    filename: &str,
    options: &MultiWordComponentNamesOptions,
    out: &mut Vec<Finding>,
) {
    let path = Path::new(filename);
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vue")) {
        return;
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    if !options.is_valid_name(stem) {
        out.push(Finding {
            rule: RULE_NAME,
            message: format!("Component name \"{stem}\" should always be multi-word."),
            start: 0,
            end: 0,
            edits: Vec::new(),
        });
    }
}
