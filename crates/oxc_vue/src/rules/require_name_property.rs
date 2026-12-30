//! `vue/require-name-property` — require a `name` property in Vue components.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CallExpression, ExportDefaultDeclaration, ExportDefaultDeclarationKind, Expression,
    NewExpression, ObjectExpression, ObjectPropertyKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Source;
use oxc_span::{GetSpan, SourceType, Span};
use serde::Deserialize;

use crate::{Finding, expr::script_source_type, sfc::SfcDocument};

pub const RULE_NAME: &str = "vue/require-name-property";
const MESSAGE: &str = "Required name property is not set.";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct RequireNamePropertyOptions {
    pub check_script_setup: bool,
}

impl RequireNamePropertyOptions {
    /// Parse ESLint options `[{ checkScriptSetup?: boolean }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())
    }
}

/// Check `vue/require-name-property` on a `.vue` SFC.
pub fn check_sfc(
    doc: &SfcDocument<'_>,
    options: RequireNamePropertyOptions,
    out: &mut Vec<Finding>,
) {
    if let Some(script_setup) = doc.scripts.iter().find(|s| s.setup) {
        if !options.check_script_setup {
            return;
        }
        let mut has_name = false;
        let mut define_options_span: Option<Span> = None;

        // Check `defineOptions({ name: ... })` inside `<script setup>`.
        let setup_alloc = Allocator::default();
        let setup_parsed = Source::from_str(
            script_setup.content,
            script_source_type(script_setup.lang),
            &setup_alloc,
        )
        .parse();
        if setup_parsed.diagnostics.is_empty() {
            let mut finder = ScriptSetupNameFinder {
                base: script_setup.content_span.start,
                define_options_span: None,
                has_name: false,
            };
            finder.visit_program(&setup_parsed.program);
            define_options_span = finder.define_options_span;
            has_name |= finder.has_name;
        }

        // Check companion non-setup `<script>` `export default { name: ... }`.
        for script in doc.scripts.iter().filter(|s| !s.setup) {
            let alloc = Allocator::default();
            let parsed =
                Source::from_str(script.content, script_source_type(script.lang), &alloc).parse();
            if parsed.diagnostics.is_empty() {
                let mut checker = CompanionScriptNameFinder { is_vue_file: true, has_name: false };
                checker.visit_program(&parsed.program);
                has_name |= checker.has_name;
            }
        }

        if !has_name {
            let (start, end) = define_options_span
                .map_or((script_setup.start_tag.start, script_setup.start_tag.end), |span| {
                    (span.start, span.end)
                });
            out.push(Finding {
                rule: RULE_NAME,
                message: MESSAGE.to_string(),
                start,
                end,
                edits: Vec::new(),
            });
        }
        return;
    }

    for script in &doc.scripts {
        check_script_components(
            script.content,
            script.content_span.start,
            script_source_type(script.lang),
            true,
            out,
        );
    }
}

/// Check `vue/require-name-property` on a standalone `.js`/`.ts`/`.jsx`/`.tsx` module.
pub fn check_module(source: &str, filename: &str, out: &mut Vec<Finding>) {
    let source_type = SourceType::from_path(filename).unwrap_or_else(|_| SourceType::ts());
    check_script_components(source, 0, source_type, false, out);
}

fn check_script_components(
    script_source: &str,
    base_offset: u32,
    source_type: SourceType,
    is_vue_file: bool,
    out: &mut Vec<Finding>,
) {
    let allocator = Allocator::default();
    let parsed = Source::from_str(script_source, source_type, &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    let mut visitor = OptionsComponentVisitor { base: base_offset, is_vue_file, out };
    visitor.visit_program(&parsed.program);
}

fn has_name_property(obj: &ObjectExpression<'_>) -> bool {
    obj.properties.iter().any(|prop_kind| match prop_kind {
        ObjectPropertyKind::ObjectProperty(prop) => {
            !prop.key.is_expression() && prop.key.is_specific_static_name("name")
        }
        ObjectPropertyKind::MethodProperty(method) => {
            !method.key.is_expression() && method.key.is_specific_static_name("name")
        }
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}

fn is_non_mixin_vue_call(call: &CallExpression<'_>) -> bool {
    if let Some(ident) = call.callee.get_identifier_reference() {
        return matches!(
            ident.name.as_str(),
            "createApp" | "defineComponent" | "defineNuxtComponent" | "component"
        );
    }
    let Some(member) = call.callee.get_member_expr() else {
        return false;
    };
    let Some(prop) = member.static_property_name() else {
        return false;
    };
    if let Expression::Identifier(obj) = member.object().get_inner_expression()
        && obj.name == "Vue"
    {
        return matches!(prop.as_str(), Some("component" | "extend"));
    }
    prop.as_str() == Some("component")
}

struct OptionsComponentVisitor<'out> {
    base: u32,
    is_vue_file: bool,
    out: &'out mut Vec<Finding>,
}

impl OptionsComponentVisitor<'_> {
    fn check_object(&mut self, obj: &ObjectExpression<'_>) {
        if !has_name_property(obj) {
            self.out.push(Finding {
                rule: RULE_NAME,
                message: MESSAGE.to_string(),
                start: self.base + obj.span.start,
                end: self.base + obj.span.end,
                edits: Vec::new(),
            });
        }
    }
}

impl<'a> Visit<'a> for OptionsComponentVisitor<'_> {
    fn visit_export_default_declaration(&mut self, decl: &ExportDefaultDeclaration<'a>) {
        if self.is_vue_file
            && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &decl.declaration
        {
            self.check_object(obj);
            return;
        }
        walk::walk_export_default_declaration(self, decl);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if is_non_mixin_vue_call(call)
            && let Some(last) = call.arguments.last().and_then(|arg| arg.as_expression())
            && let Expression::ObjectExpression(obj) = last.get_inner_expression()
        {
            self.check_object(obj);
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, expr: &NewExpression<'a>) {
        if expr.callee.get_identifier_reference().is_some_and(|id| id.name == "Vue")
            && let Some(first) = expr.arguments.first().and_then(|arg| arg.as_expression())
            && let Expression::ObjectExpression(obj) = first.get_inner_expression()
        {
            self.check_object(obj);
            return;
        }
        walk::walk_new_expression(self, expr);
    }
}

struct ScriptSetupNameFinder {
    base: u32,
    define_options_span: Option<Span>,
    has_name: bool,
}

impl<'a> Visit<'a> for ScriptSetupNameFinder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineOptions") {
            let span = call.span();
            self.define_options_span =
                Some(Span::new(self.base + span.start, self.base + span.end));
            if let Some(first) = call.arguments.first().and_then(|arg| arg.as_expression())
                && let Expression::ObjectExpression(obj) = first.get_inner_expression()
                && has_name_property(obj)
            {
                self.has_name = true;
            }
        }
        walk::walk_call_expression(self, call);
    }
}

struct CompanionScriptNameFinder {
    is_vue_file: bool,
    has_name: bool,
}

impl<'a> Visit<'a> for CompanionScriptNameFinder {
    fn visit_export_default_declaration(&mut self, decl: &ExportDefaultDeclaration<'a>) {
        if self.is_vue_file
            && let ExportDefaultDeclarationKind::ObjectExpression(obj) = &decl.declaration
            && has_name_property(obj)
        {
            self.has_name = true;
        }
        walk::walk_export_default_declaration(self, decl);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if is_non_mixin_vue_call(call)
            && let Some(last) = call.arguments.last().and_then(|arg| arg.as_expression())
            && let Expression::ObjectExpression(obj) = last.get_inner_expression()
            && has_name_property(obj)
        {
            self.has_name = true;
        }
        walk::walk_call_expression(self, call);
    }
}
