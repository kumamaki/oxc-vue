//! `vue/no-parsing-error` — disallow parsing errors in `<template>` and `<style>` `v-bind(...)`.

use crate::{
    Finding,
    html_errors::{NoParsingErrorOptions, scan_sfc_parse_errors},
    sfc::SfcDocument,
};

pub const RULE_NAME: &str = "vue/no-parsing-error";

pub fn check(doc: &SfcDocument<'_>, options: &NoParsingErrorOptions, out: &mut Vec<Finding>) {
    let mut errors = Vec::new();
    scan_sfc_parse_errors(doc, options, &mut errors);
    for error in errors {
        out.push(Finding {
            rule: RULE_NAME,
            message: error.message.to_string(),
            start: error.start,
            end: error.end,
            edits: Vec::new(),
        });
    }
}
