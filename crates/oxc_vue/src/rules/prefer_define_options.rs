//! `vue/prefer-define-options` — enforce `defineOptions` instead of `export default` alongside `<script setup>`.

use oxc_allocator::Allocator;
use oxc_ast::ast::{CallExpression, Statement};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Source;
use oxc_span::GetSpan;

use crate::{Edit, Finding, expr::script_source_type, sfc::SfcDocument};

pub const RULE_NAME: &str = "vue/prefer-define-options";

pub fn check(doc: &SfcDocument<'_>, out: &mut Vec<Finding>) {
    let Some(script_setup) = doc.scripts.iter().find(|s| s.setup) else {
        return;
    };
    let Some(normal_script) = doc.scripts.iter().find(|s| !s.setup) else {
        return;
    };

    // Parse `<script setup>` to locate `defineOptions(...)` and the last `import` declaration.
    let setup_alloc = Allocator::default();
    let setup_parsed =
        Source::from_str(script_setup.content, script_source_type(script_setup.lang), &setup_alloc)
            .parse();
    if !setup_parsed.diagnostics.is_empty() {
        return;
    }

    let mut has_define_options = false;
    let mut last_import_end: Option<u32> = None;
    for stmt in &setup_parsed.program.body {
        if let Statement::ImportDeclaration(import_decl) = stmt {
            last_import_end = Some(script_setup.content_span.start + import_decl.span.end);
        }
    }
    let mut setup_finder = DefineOptionsFinder { found: false };
    setup_finder.visit_program(&setup_parsed.program);
    if setup_finder.found {
        has_define_options = true;
    }

    // Parse normal `<script>` to locate `export default ...`.
    let normal_alloc = Allocator::default();
    let normal_parsed = Source::from_str(
        normal_script.content,
        script_source_type(normal_script.lang),
        &normal_alloc,
    )
    .parse();
    if !normal_parsed.diagnostics.is_empty() {
        return;
    }

    let Some(export_default) = normal_parsed.program.body.iter().find_map(|stmt| match stmt {
        Statement::ExportDefaultDeclaration(decl) => Some(decl),
        _ => None,
    }) else {
        return;
    };

    let base = normal_script.content_span.start;
    let export_start = base + export_default.span.start;
    let export_end = base + export_default.span.end;

    let edits = if has_define_options {
        Vec::new()
    } else {
        let decl_span = export_default.declaration.span();
        let decl_text = &normal_script.content[decl_span.start as usize..decl_span.end as usize];

        // Remove the entire `<script>...</script>` block when `export default` is its only
        // non-whitespace content (no sibling statements or comments outside it).
        let only_content =
            normal_script.content[..export_default.span.start as usize].trim().is_empty()
                && normal_script.content[export_default.span.end as usize..].trim().is_empty();

        let (mut remove_start, remove_end) = if only_content {
            (normal_script.block_span.start, normal_script.block_span.end)
        } else {
            (export_start, export_end)
        };

        // Mirror ESLint: if only whitespace precedes `remove_start` on its line, include
        // the preceding line break (or start of file on line 1).
        remove_start = extend_remove_start_over_empty_line_prefix(doc.source, remove_start);

        let insert_pos = last_import_end.unwrap_or(script_setup.start_tag.end);
        let insert_text = format!("\ndefineOptions({decl_text})\n");

        vec![
            Edit { start: remove_start, end: remove_end, text: String::new() },
            Edit { start: insert_pos, end: insert_pos, text: insert_text },
        ]
    };

    out.push(Finding {
        rule: RULE_NAME,
        message: "Use `defineOptions` instead of default export.".to_string(),
        start: export_start,
        end: export_end,
        edits,
    });
}

fn extend_remove_start_over_empty_line_prefix(source: &str, start: u32) -> u32 {
    let bytes = source.as_bytes();
    let idx = start as usize;
    let line_start = bytes[..idx].iter().rposition(|&b| b == b'\n').map_or(0, |pos| pos + 1);
    if source[line_start..idx].trim().is_empty() {
        if line_start == 0 {
            return 0;
        }
        // Step back over `\n` (and `\r` if CRLF) to the end of the previous line.
        let mut prev = line_start - 1;
        if prev > 0 && bytes[prev - 1] == b'\r' {
            prev -= 1;
        }
        return u32::try_from(prev).unwrap_or(start);
    }
    start
}

struct DefineOptionsFinder {
    found: bool,
}

impl<'a> Visit<'a> for DefineOptionsFinder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if call.callee.get_identifier_reference().is_some_and(|id| id.name == "defineOptions") {
            self.found = true;
            return;
        }
        walk::walk_call_expression(self, call);
    }
}
