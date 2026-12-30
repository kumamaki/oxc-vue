//! `vue/restricted-component-names` — enforce using only allowed component names in `<template>`.

use oxc_htmlish_parser::ast::{NodeId, NodeKind, Root};
use serde::Deserialize;

use crate::{
    Finding,
    regex_match::PatternMatcher,
    sfc::{SfcDocument, has_v_pre},
    tags::is_reserved_component_tag,
};

pub const RULE_NAME: &str = "vue/restricted-component-names";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawOptions {
    allow: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct RestrictedComponentNamesOptions {
    allow: PatternMatcher,
}

impl RestrictedComponentNamesOptions {
    /// Parse ESLint options `[{ allow?: string[] }]`.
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
        let allow = PatternMatcher::compile(&parsed.allow)?;
        Ok(Self { allow })
    }
}

pub fn check(
    doc: &SfcDocument<'_>,
    options: &RestrictedComponentNamesOptions,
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
    options: &RestrictedComponentNamesOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        let name = element.key;
        if !is_reserved_component_tag(name) && !options.allow.is_match(name) {
            out.push(Finding {
                rule: RULE_NAME,
                message: format!("Component name \"{name}\" is not allowed."),
                start: node.span.start,
                end: node.span.end,
                edits: Vec::new(),
            });
        }
        walk_children(root, id, source, options, out);
    }
}
