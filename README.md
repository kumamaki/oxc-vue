<p align="center">
  <br>
  <a href="https://oxc.rs" target="_blank" rel="noopener noreferrer">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://oxc.rs/oxc-light.svg">
      <source media="(prefers-color-scheme: light)" srcset="https://oxc.rs/oxc-dark.svg">
      <img alt="Oxc logo" src="https://oxc.rs/oxc-dark.svg" height="56">
    </picture>
  </a>
  <br>
</p>

<h1 align="center">Oxc with Native Vue SFC Linting</h1>

<p align="center">
  A fork of <a href="https://github.com/oxc-project/oxc">Oxc</a> that adds full native Rust Vue Single-File Component and template linting to <code>oxlint</code>.
</p>

<div align="center">

[![MIT licensed][license-badge]][license-url]

</div>

---

This fork extends [Oxc](https://oxc.rs) with [`oxc_vue`](./crates/oxc_vue), a native Rust linter for `.vue` templates, directives, `<style>` bindings, and cross-block `<script>` + `<template>` semantics. You get `eslint-plugin-vue` rule coverage inside `oxlint` with no Node.js plugin bridge and no external linter runtime.

## What Makes This Fork Special

- **All non-formatting Vue 3 `eslint-plugin-vue` rules in Rust.** `oxlint` runs 210 Vue 3 rules natively: 61 script rules in [`oxc_linter`](./crates/oxc_linter/src/rules/vue) and 149 template, SFC, and cross-block rules in [`oxc_vue`](./crates/oxc_vue), including all 22 `vue/no-deprecated-*` guards against legacy Vue 2 syntax. Every rule uses its canonical `vue/<name>` ID and honors `<!-- eslint-disable -->` template suppressions.
- **Native ESLint option schemas for 105 Vue 3 rules.** Drop existing `eslint-plugin-vue` rule tuples (`["error", "always", { "ignore": [...] }]`) straight into `.oxlintrc.json` across 81 template/SFC rules and 24 script rules. Generated JSON Schema and TypeScript config types validate your options in the CLI and editor without a separate config file or adapter layer.
- **57 autofixable Vue rules with multi-pass `--fix`.** `oxlint --fix` runs up to 10 passes on modified files (matching ESLint's `verifyAndFix`) with zero overhead on clean files. Overlapping cross-rule edits and multi-attribute reorders converge in a single run.
- **One parser stack, one 16 MB binary.** `oxc_vue` parses Vue templates with `oxc-htmlish-parser` (`Dialect::Vue`) and parses scripts, template expressions, and `<style>` `v-bind(...)` expressions with `oxc_parser` on Oxc's bump allocator. No V8 isolate or third-party Vue compiler runs during linting.
- **Verified against real Vue 3 code and upstream tests.** On a 584-file production Vue 3 + TypeScript app running 142 Vue 3 rules, native `oxlint` produces 0 diagnostic diffs (8,142 identical findings) against `eslint-plugin-vue`. Against the 10,976-case upstream `eslint-plugin-vue` suite using `verifyAndFix()`, native `oxlint --fix` hits 0 convergence diffs.
- **Linting only, no formatter overlap.** Layout and indentation rules (such as `vue/html-indent` and `vue/script-indent`) stay out of scope. Pair `oxlint` with `oxfmt` or Prettier for formatting.

## Who Needs This

- **Vue 3 and Nuxt teams tired of slow ESLint runs.** Replace `eslint-plugin-vue` and `vue-eslint-parser` in CI and editor save hooks while keeping the same rule names and option configs.
- **TypeScript + Vue monorepos already using Oxlint.** Lint `.ts`, `.tsx`, and `.vue` files from one `.oxlintrc.json` without paying the latency and memory cost of the JS plugin bridge.
- **Tooling authors building on Oxc.** Reuse [`crates/oxc_vue`](./crates/oxc_vue) directly on Oxc's AST, span, and allocator primitives.

## Performance and Memory

Measured on an Apple M3 Max (14 cores, 36 GB RAM). Each number is the median of 7 runs after 1 warm-up run; peak resident set size (RSS) comes from `/usr/bin/time -l`.

### Full Vue 3 + TypeScript App (142 Rules, 0 Diffs)

All four linters run the exact same 142 Vue 3 rules across 584 production files (333 `.vue` SFCs + 251 `.ts` modules) and report the same 8,142 diagnostics.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/benchmarks/speed-dark.svg">
    <img alt="Lint speed comparison across 584 Vue 3 and TypeScript files" src="./assets/benchmarks/speed-light.svg" width="820">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/benchmarks/memory-dark.svg">
    <img alt="Peak memory comparison across 584 Vue 3 and TypeScript files" src="./assets/benchmarks/memory-light.svg" width="820">
  </picture>
</p>

| Linter                                   | Wall time (median) | Speedup vs ESLint |     Peak RSS | Memory vs ESLint |
| ---------------------------------------- | -----------------: | ----------------: | -----------: | ---------------: |
| **Oxlint + `oxc_vue` (native binary)**   |        **34.3 ms** |         **93.2x** |  **57.8 MB** |    **9.0x less** |
| **Oxlint + `oxc_vue` (Node CLI)**        |        **68.3 ms** |         **46.8x** | **113.4 MB** |    **4.6x less** |
| Oxlint + JS plugin (`eslint-plugin-vue`) |           2,849 ms |              1.1x |     464.4 MB |        1.1x less |
| ESLint 10 + `eslint-plugin-vue`          |           3,196 ms |              1.0x |     521.7 MB |             1.0x |

### Native Rust Head-to-Head vs Vize (135 Shared `vue/*` Rules)

Both standalone native binaries (bypassing Node wrappers) run the exact same 135 shared `vue/*` rules across the exact same 333 `.vue` SFCs, using Vize's `preset: "incremental"` so no non-Vue categories (`a11y`, `css`, `vapor`, `script`, `html`) run.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/benchmarks/vize-head-to-head-dark.svg">
    <img alt="Native Rust head-to-head comparison against Vize on 333 Vue 3 SFCs" src="./assets/benchmarks/vize-head-to-head-light.svg" width="820">
  </picture>
</p>

| Linter (standalone native binary)      | Wall time (median) | Speedup vs Vize |    Peak RSS | Memory vs Vize |
| -------------------------------------- | -----------------: | --------------: | ----------: | -------------: |
| **Oxlint + `oxc_vue` (native binary)** |        **23.2 ms** |        **1.8x** | **46.6 MB** |  **1.2x less** |
| Vize `1.0.0-alpha.4` (native binary)   |            42.1 ms |            1.0x |     55.8 MB |           1.0x |

The lead holds across output modes (`27.2 ms` vs `35.8 ms` with `-f json`; `23.1 ms` vs `34.5 ms` with `--quiet`). Your numbers will vary with file size, rule selection, and CPU count.

### Why It Is Fast and Light

- **One pooled arena and one parser stack.** Each rayon worker reuses Oxc's bump allocator across files instead of allocating a fresh arena per file. `oxc-htmlish-parser` parses `.vue` markup and `oxc_parser` parses `<script>` blocks, template expressions, and `<style>` `v-bind(...)` expressions on that same arena.
- **Zero-copy SFC slicing and single-parse scripts.** `oxc_vue` borrows `<template>`, `<script>`, `<style>`, and custom blocks from the source buffer without copying strings, and lazily caches each `<script>` AST parse once per file across all 149 rules. The 61 pure-script Vue rules run inside Oxlint's existing single-pass semantic visitor.
- **Prebuilt config state.** `oxlint` builds the active `VueLinter` (enabled rules and parsed options) once per resolved config on `ResolvedLinterState` and shares it read-only across worker threads. Plain `.ts` and `.js` files skip `oxc_vue` when no Vue module rule is active.
- **Focused binary scope.** Standalone `oxlint` ships as a 16 MB Rust binary built for linting, without a bundled Vue compiler, CSS engine, a11y engine, or locale catalog. All-in-one toolchains like Vize cover compilation, formatting, type-checking, LSP, and multi-category linting, which trades some startup time and resident memory for that broader scope.

## Quickstart

### Install from npm

Prebuilt native bindings ship for macOS (`arm64`, `x64`) and Linux (`x64-gnu`, `arm64-gnu`, `x64-musl`).

1. Install `oxc-vue` as a drop-in alias for `oxlint`:

   ```bash
   pnpm add -D oxlint@npm:oxc-vue
   ```

2. Enable the `vue` plugin and any ESLint rule options in `.oxlintrc.json`:

   ```json
   {
     "plugins": ["vue"],
     "rules": {
       "vue/require-v-for-key": "error",
       "vue/no-mutating-props": "error",
       "vue/no-unused-components": "warn",
       "vue/attributes-order": ["warn", { "alphabetical": true }],
       "vue/block-order": ["error", { "order": ["script", "template", "style"] }],
       "vue/define-macros-order": ["error", { "order": ["defineOptions", "defineProps", "defineEmits", "defineSlots"] }],
       "vue/html-self-closing": ["error", { "html": { "void": "always", "normal": "never", "component": "always" } }],
       "vue/multi-word-component-names": ["error", { "ignores": ["index", "default"] }]
     }
   }
   ```

3. Run `oxlint` (or `oxlint --fix`) across your `.ts`, `.tsx`, `.js`, and `.vue` files:

   ```bash
   pnpm exec oxlint .
   pnpm exec oxlint --fix .
   ```

### Build from source

Build the standalone native binary:

```bash
cargo build --release --features allocator -p oxlint --bin oxlint
```

Or build the Node CLI and NAPI package:

```bash
cd apps/oxlint && pnpm run build
```

## Architecture

- [`crates/oxc_vue`](./crates/oxc_vue) parses `.vue` files with `oxc-htmlish-parser`, parses embedded `<script>` blocks and template expressions with `oxc_parser`, evaluates all 149 template and cross-block Vue 3 rules, and applies `<!-- eslint-disable -->` suppressions.
- [`crates/oxc_linter/src/vue_template.rs`](./crates/oxc_linter/src/vue_template.rs) connects `oxc_vue` to `oxlint`, validates rule options, prebuilds per-config linters on `ResolvedLinterState`, and converts findings and edits into Oxlint diagnostics and fixes.
- [`crates/oxc_linter/src/rules/vue`](./crates/oxc_linter/src/rules/vue) hosts the 61 pure-script Vue rules that run on Oxc's semantic graph.

## Credits

This project stands on the work of several open-source teams:

- **[Oxc](https://github.com/oxc-project/oxc)** by VoidZero and the Oxc contributors, for the parser, semantic analyzer, allocator, and `oxlint` engine this fork builds on.
- **[Vize](https://github.com/ubugeeei-prod/vize)** by [ubugeeei](https://github.com/ubugeeei), whose native Rust Vue toolchain inspired this approach. Vize's SFC linter set the performance and design bar we built toward inside Oxc.
- **[eslint-plugin-vue](https://github.com/vuejs/eslint-plugin-vue)** by the Vue.js team and contributors, for defining the Vue linting rules, option schemas, and conformance test suite.
- **[oxc-htmlish-parser](https://crates.io/crates/oxc-htmlish-parser)** and **[magurotuna](https://github.com/magurotuna)** for Vue/HTML parsing on Oxc's allocator and the language-plugin groundwork in Oxc.

## License

MIT License. See [LICENSE](./LICENSE) and [THIRD-PARTY-LICENSE](./THIRD-PARTY-LICENSE).

[license-badge]: https://img.shields.io/badge/license-MIT-blue.svg
[license-url]: ./LICENSE
