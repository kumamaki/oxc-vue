//! `vue/no-deprecated-html-elements` — disallow deprecated HTML elements in `<template>`.

use oxc_htmlish_parser::ast::{Namespace, NodeId, NodeKind, Root};
use serde::Deserialize;

use crate::{
    Finding,
    regex_match::PatternMatcher,
    sfc::{SfcDocument, has_is_attribute, has_v_pre},
    tags::is_deprecated_html_tag,
};

pub const RULE_NAME: &str = "vue/no-deprecated-html-elements";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawOptions {
    ignores: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct NoDeprecatedHtmlElementsOptions {
    ignores: PatternMatcher,
}

impl NoDeprecatedHtmlElementsOptions {
    /// Parse ESLint options `[{ ignores?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation or contain an invalid regex.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        let ignores = PatternMatcher::compile(&parsed.ignores)?;
        Ok(Self { ignores })
    }
}

pub fn check(
    doc: &SfcDocument<'_>,
    options: &NoDeprecatedHtmlElementsOptions,
    out: &mut Vec<Finding>,
) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, options, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    options: &NoDeprecatedHtmlElementsOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        if element.namespace == Namespace::Html
            && is_deprecated_html_tag(element.key)
            && !options.ignores.is_match(element.key)
            && !has_is_attribute(element, source)
        {
            out.push(Finding {
                rule: RULE_NAME,
                message: format!("The `<{}>` element is deprecated.", element.key),
                start: element.start_tag.start,
                end: element.start_tag.end,
                edits: Vec::new(),
            });
        }
        walk_children(root, id, source, options, out);
    }
}
