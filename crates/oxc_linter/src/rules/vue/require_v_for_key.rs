use oxc_macros::declare_oxc_lint;

use crate::rule::Rule;

#[derive(Debug, Default, Clone)]
pub struct RequireVForKey;

declare_oxc_lint!(
    /// ### What it does
    ///
    /// Require a `key` on every element rendered with `v-for`.
    ///
    /// ### Why is this bad?
    ///
    /// Without a key, Vue reuses elements by position, so component state and DOM state can end up
    /// on the wrong item after the list changes.
    ///
    /// ### Examples
    ///
    /// Examples of **incorrect** code for this rule:
    /// ```vue
    /// <template>
    ///   <li v-for="item in items"></li>
    /// </template>
    /// ```
    ///
    /// Examples of **correct** code for this rule:
    /// ```vue
    /// <template>
    ///   <li v-for="item in items" :key="item.id"></li>
    /// </template>
    /// ```
    RequireVForKey,
    vue,
    correctness,
    version = "next",
    short_description = "Require a `key` on every element rendered with `v-for`.",
);

/// Runs on the whole `.vue` file in [`crate::vue_template`], not on the AST of its scripts.
impl Rule for RequireVForKey {}

#[test]
fn test() {
    use crate::tester::Tester;

    let pass = vec![
        r#"<template><div v-for="x in list" :key="x"></div></template>"#,
        r#"<template><!-- eslint-disable-next-line vue/require-v-for-key -->
<div v-for="x in list"></div></template>"#,
    ];

    let fail = vec![
        r#"<template><div v-for="x in list"></div></template>"#,
        r#"<script setup lang="ts">
const list: string[] = []
</script>

<template>
  <ul><li v-for="x in list">{{ x }}</li></ul>
</template>"#,
    ];

    Tester::new(RequireVForKey::NAME, RequireVForKey::PLUGIN, pass, fail)
        .change_rule_path_extension("vue")
        .test_and_snapshot();
}
