//! `vue/no-dollar-el` — disallow using `$el` in `<template>` and `<script>`.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, AssignmentTargetPropertyProperty,
    BindingPattern, BindingProperty, CallExpression, ComputedMemberExpression, Expression,
    FormalParameters, Function, IdentifierReference, NewExpression, Program,
    StaticMemberExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_htmlish_parser::ast::{AttributeKind, Element, Interpolation, NodeId, NodeKind, Root};
use oxc_parser::{ParseOptions, Source};
use oxc_span::{GetSpan, SourceType};
use rustc_hash::FxHashSet;

use crate::{
    Finding,
    expr::{extract_v_for_binding_names, split_v_for_raw},
    sfc::{SfcDocument, has_v_pre},
};

pub const RULE_NAME: &str = "vue/no-dollar-el";
const MESSAGE: &str = "Unexpected use of `$el`. Use a template ref instead.";

/// Check `vue/no-dollar-el` on a `.vue` SFC (both `<template>` and `<script>` blocks).
pub fn check_sfc(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    if let (Some(root), Some(template)) = (&doc.root, &doc.template)
        && let Some(template_id) = template.node_id
    {
        let mut bound_vars = FxHashSet::default();
        walk_template(root, template_id, doc.source, &mut bound_vars, out);
    }

    for script in &doc.scripts {
        let source_type = script_source_type(script.lang);
        check_script_source(
            script.content,
            script.content_span.start,
            source_type,
            true,
            script.setup,
            out,
        );
    }
}

fn script_source_type(lang: Option<&str>) -> SourceType {
    match lang {
        Some(l) if l.eq_ignore_ascii_case("tsx") => SourceType::tsx(),
        Some(l) if l.eq_ignore_ascii_case("jsx") => SourceType::jsx(),
        Some(l)
            if l.eq_ignore_ascii_case("js")
                || l.eq_ignore_ascii_case("mjs")
                || l.eq_ignore_ascii_case("cjs") =>
        {
            SourceType::mjs()
        }
        _ => SourceType::ts(),
    }
}

fn walk_template(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    bound_vars: &mut FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        match &node.kind {
            NodeKind::Interpolation(_) => {
                let expr_span = Interpolation::expression(node.span);
                check_template_expression(
                    expr_span.slice(source),
                    expr_span.start,
                    false,
                    bound_vars,
                    out,
                );
            }
            NodeKind::Element(element) => {
                if has_v_pre(element, source) {
                    continue;
                }
                let added = collect_element_bound_vars(element, source, bound_vars);

                for attr in &element.attributes {
                    let AttributeKind::Vue(dir) = &attr.kind else {
                        continue;
                    };
                    if let Some(arg) = dir.argument
                        && arg.dynamic
                    {
                        let inner_start = arg.span.start + 1;
                        let inner_end = arg.span.end.saturating_sub(1);
                        if inner_start < inner_end {
                            check_template_expression(
                                &source[inner_start as usize..inner_end as usize],
                                inner_start,
                                false,
                                bound_vars,
                                out,
                            );
                        }
                    }

                    let dir_name = dir.name.slice(source);
                    if dir_name == "slot" || dir_name == "#" {
                        // Slot value is a binding pattern, not a value expression.
                        continue;
                    }
                    if dir_name == "for" {
                        if let Some(vfor) = &dir.for_expression {
                            check_template_expression(
                                vfor.source.slice(source),
                                vfor.source.start,
                                false,
                                bound_vars,
                                out,
                            );
                        } else if let Some(val) = attr.value
                            && let Some((_, rhs)) = split_v_for_raw(val.span.slice(source))
                        {
                            let rhs_offset = (rhs.as_ptr() as usize)
                                .saturating_sub(val.span.slice(source).as_ptr() as usize);
                            check_template_expression(
                                rhs,
                                val.span.start + u32::try_from(rhs_offset).unwrap_or(0),
                                false,
                                bound_vars,
                                out,
                            );
                        }
                        continue;
                    }

                    if let Some(val) = attr.value {
                        let is_event = matches!(dir_name, "on" | "@");
                        check_template_expression(
                            val.span.slice(source),
                            val.span.start,
                            is_event,
                            bound_vars,
                            out,
                        );
                    }
                }

                walk_template(root, id, source, bound_vars, out);

                for name in added {
                    bound_vars.remove(&name);
                }
            }
            _ => {}
        }
    }
}

fn collect_element_bound_vars(
    element: &Element<'_>,
    source: &str,
    bound_vars: &mut FxHashSet<String>,
) -> Vec<String> {
    let mut added = Vec::new();
    for attr in &element.attributes {
        let AttributeKind::Vue(dir) = &attr.kind else {
            continue;
        };
        let dir_name = dir.name.slice(source);
        let mut extracted = Vec::new();
        if dir_name == "for" {
            if let Some(vfor) = &dir.for_expression {
                extract_v_for_binding_names(vfor.aliases.slice(source), &mut extracted);
            } else if let Some(val) = attr.value
                && let Some((lhs, _)) = split_v_for_raw(val.span.slice(source))
            {
                extract_v_for_binding_names(lhs, &mut extracted);
            }
        } else if (dir_name == "slot" || dir_name == "#")
            && let Some(val) = attr.value
        {
            extract_v_for_binding_names(val.span.slice(source), &mut extracted);
        }
        for name in extracted {
            if bound_vars.insert(name.clone()) {
                added.push(name);
            }
        }
    }
    added
}

fn check_template_expression(
    expr_source: &str,
    base_offset: u32,
    is_event_handler: bool,
    outer_bound_vars: &FxHashSet<String>,
    out: &mut Vec<Finding>,
) {
    if !expr_source.contains("$el") {
        return;
    }
    let allocator = Allocator::default();
    let wrapped = format!("({expr_source}\n);");
    let parsed = Source::from_str(&wrapped, SourceType::ts(), &allocator).parse();
    if parsed.diagnostics.is_empty() {
        let mut visitor = TemplateExprVisitor {
            base: base_offset,
            prefix_len: 1,
            bound_vars: outer_bound_vars.clone(),
            out,
        };
        visitor.visit_program(&parsed.program);
        return;
    }

    if is_event_handler {
        let stmt_parsed =
            Source::from_str(expr_source, SourceType::ts(), &allocator).parse_with_options(
                ParseOptions { allow_return_outside_function: true, ..ParseOptions::default() },
            );
        if stmt_parsed.diagnostics.is_empty() {
            let mut visitor = TemplateExprVisitor {
                base: base_offset,
                prefix_len: 0,
                bound_vars: outer_bound_vars.clone(),
                out,
            };
            visitor.visit_program(&stmt_parsed.program);
        }
    }
}

struct TemplateExprVisitor<'out> {
    base: u32,
    prefix_len: u32,
    bound_vars: FxHashSet<String>,
    out: &'out mut Vec<Finding>,
}

impl TemplateExprVisitor<'_> {
    fn report(&mut self, span: oxc_span::Span) {
        let start = self.base + span.start.saturating_sub(self.prefix_len);
        let end = self.base + span.end.saturating_sub(self.prefix_len);
        self.out.push(Finding {
            rule: RULE_NAME,
            message: MESSAGE.to_string(),
            start,
            end,
            edits: Vec::new(),
        });
    }

    fn push_params(&mut self, params: &FormalParameters<'_>) -> Vec<String> {
        let mut added = Vec::new();
        for param in &params.items {
            collect_pattern_names(&param.pattern, &mut self.bound_vars, &mut added);
        }
        if let Some(rest) = &params.rest {
            collect_pattern_names(&rest.rest.argument, &mut self.bound_vars, &mut added);
        }
        added
    }

    fn pop_names(&mut self, names: Vec<String>) {
        for name in names {
            self.bound_vars.remove(&name);
        }
    }
}

impl<'a> Visit<'a> for TemplateExprVisitor<'_> {
    fn visit_static_member_expression(&mut self, expr: &StaticMemberExpression<'a>) {
        if expr.property.name == "$el" {
            self.report(expr.property.span);
        }
        walk::walk_static_member_expression(self, expr);
    }

    fn visit_computed_member_expression(&mut self, expr: &ComputedMemberExpression<'a>) {
        if let Some(name) = expr.static_property_name()
            && name.as_str() == Some("$el")
        {
            self.report(expr.expression.span());
        }
        walk::walk_computed_member_expression(self, expr);
    }

    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        if ident.name == "$el" && !self.bound_vars.contains("$el") {
            self.report(ident.span);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        let added = self.push_params(&arrow.params);
        walk::walk_arrow_function_expression(self, arrow);
        self.pop_names(added);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let added = self.push_params(&func.params);
        walk::walk_function(self, func, flags);
        self.pop_names(added);
    }

    fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, decl);
        let mut ignored = Vec::new();
        collect_pattern_names(&decl.id, &mut self.bound_vars, &mut ignored);
    }
}

fn check_script_source(
    script_source: &str,
    base_offset: u32,
    source_type: SourceType,
    is_vue_file: bool,
    is_script_setup: bool,
    out: &mut Vec<Finding>,
) {
    if !script_source.contains("$el") {
        return;
    }
    let allocator = Allocator::default();
    let parsed = Source::from_str(script_source, source_type, &allocator).parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    let mut visitor = ScriptVisitor {
        base: base_offset,
        is_vue_file,
        vue_depth: usize::from(is_script_setup),
        out,
    };
    visitor.visit_program(&parsed.program);
}

struct ScriptVisitor<'out> {
    base: u32,
    is_vue_file: bool,
    vue_depth: usize,
    out: &'out mut Vec<Finding>,
}

impl ScriptVisitor<'_> {
    fn report(&mut self, span: oxc_span::Span) {
        self.out.push(Finding {
            rule: RULE_NAME,
            message: MESSAGE.to_string(),
            start: self.base + span.start,
            end: self.base + span.end,
            edits: Vec::new(),
        });
    }
}

impl<'a> Visit<'a> for ScriptVisitor<'_> {
    fn visit_program(&mut self, program: &Program<'a>) {
        walk::walk_program(self, program);
    }

    fn visit_export_default_declaration(
        &mut self,
        decl: &oxc_ast::ast::ExportDefaultDeclaration<'a>,
    ) {
        let enter_vue = self.is_vue_file
            && self.vue_depth == 0
            && matches!(
                decl.declaration,
                oxc_ast::ast::ExportDefaultDeclarationKind::ObjectExpression(_)
            );
        if enter_vue {
            self.vue_depth += 1;
        }
        walk::walk_export_default_declaration(self, decl);
        if enter_vue {
            self.vue_depth -= 1;
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if is_vue_component_call(call)
            && let Some(last) = call.arguments.last().and_then(|arg| arg.as_expression())
            && matches!(last.get_inner_expression(), Expression::ObjectExpression(_))
        {
            self.visit_expression(&call.callee);
            for arg in &call.arguments[..call.arguments.len() - 1] {
                self.visit_argument(arg);
            }
            self.vue_depth += 1;
            self.visit_expression(last);
            self.vue_depth -= 1;
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, expr: &NewExpression<'a>) {
        if expr.callee.get_identifier_reference().is_some_and(|id| id.name == "Vue")
            && let Some(first) = expr.arguments.first().and_then(|arg| arg.as_expression())
            && matches!(first.get_inner_expression(), Expression::ObjectExpression(_))
        {
            self.visit_expression(&expr.callee);
            self.vue_depth += 1;
            self.visit_expression(first);
            self.vue_depth -= 1;
            for arg in &expr.arguments[1..] {
                self.visit_argument(arg);
            }
            return;
        }
        walk::walk_new_expression(self, expr);
    }

    fn visit_static_member_expression(&mut self, expr: &StaticMemberExpression<'a>) {
        if self.vue_depth > 0 && expr.property.name == "$el" {
            self.report(expr.property.span);
        }
        walk::walk_static_member_expression(self, expr);
    }

    fn visit_computed_member_expression(&mut self, expr: &ComputedMemberExpression<'a>) {
        if self.vue_depth > 0
            && let Some(name) = expr.static_property_name()
            && name.as_str() == Some("$el")
        {
            self.report(expr.expression.span());
        }
        walk::walk_computed_member_expression(self, expr);
    }

    fn visit_binding_property(&mut self, prop: &BindingProperty<'a>) {
        if self.vue_depth > 0 && prop.key.is_specific_static_name("$el") {
            self.report(prop.key.span());
        }
        walk::walk_binding_property(self, prop);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        prop: &AssignmentTargetPropertyProperty<'a>,
    ) {
        if self.vue_depth > 0 && prop.name.is_specific_static_name("$el") {
            self.report(prop.name.span());
        }
        walk::walk_assignment_target_property_property(self, prop);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        prop: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if self.vue_depth > 0 && prop.binding.name == "$el" {
            self.report(prop.binding.span);
        }
        walk::walk_assignment_target_property_identifier(self, prop);
    }
}

fn is_vue_component_call(call: &CallExpression<'_>) -> bool {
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
        return matches!(prop.as_str(), Some("component" | "mixin" | "extend"));
    }
    matches!(prop.as_str(), Some("component" | "mixin"))
}

fn collect_pattern_names(
    pattern: &BindingPattern<'_>,
    bound: &mut FxHashSet<String>,
    added: &mut Vec<String>,
) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => {
            let name = id.name.to_string();
            if bound.insert(name.clone()) {
                added.push(name);
            }
        }
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collect_pattern_names(&prop.value, bound, added);
            }
            if let Some(rest) = &obj.rest {
                collect_pattern_names(&rest.argument, bound, added);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for elem in &arr.elements {
                if let Some(binding) = elem.as_binding_pattern() {
                    collect_pattern_names(binding, bound, added);
                }
            }
            if let Some(rest) = &arr.rest {
                collect_pattern_names(&rest.argument, bound, added);
            }
        }
        BindingPattern::AssignmentPattern(assign) => {
            collect_pattern_names(&assign.left, bound, added);
        }
    }
}
