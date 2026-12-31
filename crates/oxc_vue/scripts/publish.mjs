#!/usr/bin/env node
// Packs and publishes `oxc-vue` + its 5 platform NAPI binding packages to npm
// from locally downloaded GitHub Actions artifacts (no NPM_TOKEN in CI).

import { execFileSync, execSync } from "node:child_process";
import {
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const OXLINT_APP_DIR = join(REPO_ROOT, "apps/oxlint");
const NPM_OXLINT_DIR = join(REPO_ROOT, "npm/oxlint");
const STAGE_ROOT = join(REPO_ROOT, "target/oxc-vue-release");
const WORKFLOW_FILE = "build-oxc-vue.yml";
const GH_REPO = "kumamaki/oxc-vue";
const PACKAGE_NAME = "oxc-vue";
const REPO_URL = "git+https://github.com/kumamaki/oxc-vue.git";
const HOMEPAGE_URL = "https://github.com/kumamaki/oxc-vue";

const TARGETS = [
  {
    triple: "aarch64-apple-darwin",
    platform: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    description: "Native macOS arm64 binding for oxc-vue",
  },
  {
    triple: "x86_64-apple-darwin",
    platform: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    description: "Native macOS x64 binding for oxc-vue",
  },
  {
    triple: "x86_64-unknown-linux-gnu",
    platform: "linux-x64-gnu",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["glibc"],
    description: "Native Linux x64 (glibc) binding for oxc-vue",
  },
  {
    triple: "aarch64-unknown-linux-gnu",
    platform: "linux-arm64-gnu",
    os: ["linux"],
    cpu: ["arm64"],
    libc: ["glibc"],
    description: "Native Linux arm64 (glibc) binding for oxc-vue",
  },
  {
    triple: "x86_64-unknown-linux-musl",
    platform: "linux-x64-musl",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["musl"],
    description: "Native Linux x64 (musl) binding for oxc-vue",
  },
];

function fail(message) {
  console.error(`Error: ${message}`);
  process.exit(1);
}

function parseArgs(argv) {
  const [command, ...rest] = argv;
  if (command !== "pack" && command !== "publish") {
    fail(
      "Usage: publish.mjs <pack|publish> --version <semver> [--run <gh-run-id>] [--artifacts <dir>] [--local-only] [--dry-run] [--tag <npm-tag>] [--allow-sha-mismatch]",
    );
  }
  const opts = {
    command,
    version: null,
    runId: null,
    artifactsDir: null,
    localOnly: false,
    buildMacosLocal: false,
    dryRun: false,
    tag: "latest",
    allowShaMismatch: false,
  };
  for (let i = 0; i < rest.length; i++) {
    const arg = rest[i];
    if (arg === "--version") opts.version = rest[++i];
    else if (arg === "--run") opts.runId = rest[++i];
    else if (arg === "--artifacts") opts.artifactsDir = resolve(rest[++i]);
    else if (arg === "--local-only") opts.localOnly = true;
    else if (arg === "--build-macos-local") opts.buildMacosLocal = true;
    else if (arg === "--dry-run") opts.dryRun = true;
    else if (arg === "--tag") opts.tag = rest[++i];
    else if (arg === "--allow-sha-mismatch") opts.allowShaMismatch = true;
    else fail(`Unknown argument: ${arg}`);
  }
  if (!opts.version) fail("--version is required (e.g. --version 1.100.0-vue.1)");
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(opts.version)) {
    fail(`Invalid semver version: <${opts.version}>`);
  }
  if (opts.command === "publish" && opts.localOnly) {
    fail("--local-only cannot be used with publish; download all 5 CI target bindings first.");
  }
  return opts;
}

function hostPlatformKey() {
  if (process.platform === "darwin" && process.arch === "arm64") return "darwin-arm64";
  if (process.platform === "darwin" && process.arch === "x64") return "darwin-x64";
  if (process.platform === "linux" && process.arch === "x64") return "linux-x64-gnu";
  if (process.platform === "linux" && process.arch === "arm64") return "linux-arm64-gnu";
  return null;
}

function resolveCiRun(opts) {
  const headSha = execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  }).trim();

  let run;
  if (opts.runId) {
    const raw = execFileSync(
      "gh",
      [
        "run",
        "view",
        opts.runId,
        "--repo",
        GH_REPO,
        "--json",
        "databaseId,conclusion,headSha,status,url",
      ],
      { cwd: REPO_ROOT, encoding: "utf8" },
    );
    run = JSON.parse(raw);
  } else {
    const raw = execFileSync(
      "gh",
      [
        "run",
        "list",
        "--repo",
        GH_REPO,
        "--workflow",
        WORKFLOW_FILE,
        "--status",
        "success",
        "--limit",
        "10",
        "--json",
        "databaseId,conclusion,headSha,status,url",
      ],
      { cwd: REPO_ROOT, encoding: "utf8" },
    );
    const runs = JSON.parse(raw);
    run = runs.find((entry) => entry.headSha === headSha) ?? runs[0];
    if (!run) {
      fail(`No successful <${WORKFLOW_FILE}> runs found. Run \`just vue ci-build\` first.`);
    }
  }

  if (run.conclusion !== "success") {
    fail(
      `Run <${run.databaseId}> did not succeed (status=${run.status}, conclusion=${run.conclusion}).`,
    );
  }
  if (run.headSha !== headSha && !opts.allowShaMismatch) {
    fail(
      `CI run <${run.databaseId}> was built from <${run.headSha.slice(0, 10)}>, but local HEAD is <${headSha.slice(0, 10)}>. Checkout that commit, run \`just vue ci-build\`, or pass --allow-sha-mismatch.`,
    );
  }
  return run;
}

function collectBindings(opts, artifactsDir) {
  const found = new Map();

  if (opts.localOnly) {
    const hostKey = hostPlatformKey();
    const target = TARGETS.find((t) => t.platform === hostKey);
    if (!target) fail(`Unsupported local host platform: ${process.platform}-${process.arch}`);
    const localNode = join(OXLINT_APP_DIR, "src-js", `oxlint.${target.platform}.node`);
    if (!existsSync(localNode)) {
      fail(`Local native binary not found at <${localNode}>. Run \`just vue build\` first.`);
    }
    found.set(target.platform, localNode);
    return found;
  }

  let sourceDir = opts.artifactsDir;
  if (!sourceDir) {
    const run = resolveCiRun(opts);
    console.log(`Downloading 5 binding artifacts from CI run <${run.databaseId}> (${run.url})...`);
    rmSync(artifactsDir, { recursive: true, force: true });
    mkdirSync(artifactsDir, { recursive: true });
    execFileSync(
      "gh",
      [
        "run",
        "download",
        String(run.databaseId),
        "--repo",
        GH_REPO,
        "--pattern",
        "oxc-vue-binding-*",
        "--dir",
        artifactsDir,
      ],
      { cwd: REPO_ROOT, stdio: "inherit" },
    );
    sourceDir = artifactsDir;
  }

  for (const target of TARGETS) {
    const expectedFilename = `oxlint.${target.platform}.node`;
    const candidates = [
      join(sourceDir, `oxc-vue-binding-${target.triple}`, expectedFilename),
      join(sourceDir, expectedFilename),
    ];
    let hit = candidates.find((p) => existsSync(p));
    if (!hit && opts.buildMacosLocal && target.os.includes("darwin")) {
      if (process.platform !== "darwin") {
        fail("--build-macos-local requires running on macOS.");
      }
      console.log(`Building <${target.triple}> locally on macOS...`);
      execFileSync("rustup", ["target", "add", target.triple], {
        cwd: REPO_ROOT,
        stdio: "inherit",
      });
      execFileSync("pnpm", ["run", "build-napi-release", "--target", target.triple], {
        cwd: OXLINT_APP_DIR,
        stdio: "inherit",
      });
      const localNode = join(OXLINT_APP_DIR, "src-js", expectedFilename);
      if (existsSync(localNode)) hit = localNode;
    }
    if (!hit) {
      fail(`Missing native binding <${expectedFilename}> in <${sourceDir}>.`);
    }
    found.set(target.platform, hit);
  }
  return found;
}

function stagePackages(opts, bindings) {
  const npmDir = join(STAGE_ROOT, "npm");
  rmSync(npmDir, { recursive: true, force: true });
  mkdirSync(npmDir, { recursive: true });

  console.log("Building oxlint JS distribution...");
  execSync("pnpm --filter oxlint-app run build-js", { cwd: REPO_ROOT, stdio: "inherit" });

  const upstreamAppPkg = JSON.parse(readFileSync(join(OXLINT_APP_DIR, "package.json"), "utf8"));
  const upstreamNpmPkg = JSON.parse(readFileSync(join(NPM_OXLINT_DIR, "package.json"), "utf8"));
  const upstreamVersion = upstreamAppPkg.version;
  const licensePath = join(REPO_ROOT, "LICENSE");

  const activeTargets = opts.localOnly ? TARGETS.filter((t) => bindings.has(t.platform)) : TARGETS;

  const optionalDependencies = {};
  const bindingDirs = [];

  // 1. Stage each platform binding package: `oxc-vue-<platform>`
  for (const target of activeTargets) {
    const pkgName = `${PACKAGE_NAME}-${target.platform}`;
    const nodeFilename = `oxlint.${target.platform}.node`;
    const pkgDir = join(npmDir, pkgName);
    mkdirSync(pkgDir, { recursive: true });

    cpSync(bindings.get(target.platform), join(pkgDir, nodeFilename));
    cpSync(licensePath, join(pkgDir, "LICENSE"));
    writeFileSync(
      join(pkgDir, "README.md"),
      `# ${pkgName}\n\n${target.description}.\n\nInstalled automatically via \`${PACKAGE_NAME}\`.\n`,
    );

    const pkgJson = {
      name: pkgName,
      version: opts.version,
      description: target.description,
      license: "MIT",
      os: target.os,
      cpu: target.cpu,
      ...(target.libc ? { libc: target.libc } : {}),
      main: nodeFilename,
      files: [nodeFilename],
      homepage: HOMEPAGE_URL,
      repository: { type: "git", url: REPO_URL },
      engines: upstreamNpmPkg.engines,
      preferUnplugged: true,
    };
    writeFileSync(join(pkgDir, "package.json"), JSON.stringify(pkgJson, null, 2) + "\n");

    optionalDependencies[pkgName] = opts.version;
    bindingDirs.push({ name: pkgName, dir: pkgDir });
  }

  // 2. Stage the main `oxc-vue` package
  const mainDir = join(npmDir, PACKAGE_NAME);
  const mainDistDir = join(mainDir, "dist");
  const mainBinDir = join(mainDir, "bin");
  mkdirSync(mainDistDir, { recursive: true });
  mkdirSync(mainBinDir, { recursive: true });

  cpSync(join(OXLINT_APP_DIR, "dist"), mainDistDir, { recursive: true });
  // Strip any local `.node` files copied into `apps/oxlint/dist` during dev builds.
  for (const entry of readdirSync(mainDistDir)) {
    if (entry.endsWith(".node")) {
      rmSync(join(mainDistDir, entry));
    }
  }
  const strayNodes = readdirSync(mainDistDir).filter((f) => f.endsWith(".node"));
  if (strayNodes.length > 0) {
    fail(`Unexpected .node binaries remained in staged dist/: ${strayNodes.join(", ")}`);
  }

  // Rewrite `@oxlint/binding-<platform>` -> `oxc-vue-<platform>` and version check in `dist/bindings.js`.
  const bindingsJsPath = join(mainDistDir, "bindings.js");
  const originalBindingsJs = readFileSync(bindingsJsPath, "utf8");
  const bindingMatches = originalBindingsJs.match(/@oxlint\/binding-/g)?.length ?? 0;
  if (bindingMatches === 0) {
    fail(`Expected "@oxlint/binding-" references in <${bindingsJsPath}>, found 0.`);
  }
  let rewrittenBindingsJs = originalBindingsJs.replaceAll("@oxlint/binding-", `${PACKAGE_NAME}-`);
  if (opts.version !== upstreamVersion) {
    const quotedUpstream = `"${upstreamVersion}"`;
    const expectedMsg = `expected ${upstreamVersion} but got`;
    if (!rewrittenBindingsJs.includes(quotedUpstream)) {
      fail(`Expected version literal <${quotedUpstream}> in <${bindingsJsPath}>.`);
    }
    rewrittenBindingsJs = rewrittenBindingsJs
      .replaceAll(quotedUpstream, `"${opts.version}"`)
      .replaceAll(expectedMsg, `expected ${opts.version} but got`);
  }
  writeFileSync(bindingsJsPath, rewrittenBindingsJs);

  cpSync(join(NPM_OXLINT_DIR, "bin/oxlint"), join(mainBinDir, "oxlint"));
  chmodSync(join(mainBinDir, "oxlint"), 0o755);
  cpSync(
    join(NPM_OXLINT_DIR, "configuration_schema.json"),
    join(mainDir, "configuration_schema.json"),
  );
  cpSync(join(REPO_ROOT, "README.md"), join(mainDir, "README.md"));
  cpSync(licensePath, join(mainDir, "LICENSE"));

  const mainPkgJson = {
    name: PACKAGE_NAME,
    version: opts.version,
    description: "Oxlint with native Rust Vue 3 SFC and template linting (oxc_vue)",
    keywords: ["oxc", "oxlint", "vue", "vue3", "sfc", "linter", "eslint", "typescript"],
    homepage: HOMEPAGE_URL,
    bugs: { url: `${HOMEPAGE_URL}/issues` },
    license: "MIT",
    repository: { type: "git", url: REPO_URL },
    bin: {
      oxlint: "bin/oxlint",
      "oxc-vue": "bin/oxlint",
    },
    files: ["configuration_schema.json", "dist", "README.md", "LICENSE", "bin/oxlint"],
    type: "module",
    main: "dist/index.js",
    types: "dist/index.d.ts",
    exports: upstreamNpmPkg.exports,
    optionalDependencies,
    peerDependencies: upstreamNpmPkg.peerDependencies,
    peerDependenciesMeta: upstreamNpmPkg.peerDependenciesMeta,
    engines: upstreamNpmPkg.engines,
    preferUnplugged: true,
  };
  writeFileSync(join(mainDir, "package.json"), JSON.stringify(mainPkgJson, null, 2) + "\n");

  return { mainDir, bindingDirs };
}

function smokeTest(mainDir, bindingDirs) {
  const hostKey = hostPlatformKey();
  const hostBinding = bindingDirs.find((b) => b.name === `${PACKAGE_NAME}-${hostKey}`);
  if (!hostBinding) {
    console.log(`Skipping local smoke test: no staged binding for host <${hostKey}>.`);
    return;
  }

  const sandbox = mkdtempSync(join(tmpdir(), "oxc-vue-smoke-"));
  try {
    const nm = join(sandbox, "node_modules");
    mkdirSync(nm, { recursive: true });
    cpSync(mainDir, join(nm, PACKAGE_NAME), { recursive: true });
    cpSync(hostBinding.dir, join(nm, hostBinding.name), { recursive: true });

    const binPath = join(nm, PACKAGE_NAME, "bin/oxlint");
    const env = { ...process.env, NAPI_RS_ENFORCE_VERSION_CHECK: "1" };

    const versionOut = execFileSync(process.execPath, [binPath, "--version"], {
      cwd: sandbox,
      env,
      encoding: "utf8",
    }).trim();
    console.log(`Smoke test --version: ${versionOut}`);

    // Verify a Vue template rule actually fires through the packed binary.
    writeFileSync(
      join(sandbox, ".oxlintrc.json"),
      JSON.stringify({ plugins: ["vue"], rules: { "vue/require-v-for-key": "error" } }),
    );
    writeFileSync(
      join(sandbox, "App.vue"),
      '<template><ul><li v-for="item in items">{{ item }}</li></ul></template>\n',
    );
    let failedAsExpected = false;
    try {
      execFileSync(process.execPath, [binPath, "-c", ".oxlintrc.json", "App.vue"], {
        cwd: sandbox,
        env,
        encoding: "utf8",
        stdio: "pipe",
      });
    } catch (error) {
      const output = `${error.stdout ?? ""}${error.stderr ?? ""}`;
      if (output.includes("require-v-for-key")) {
        failedAsExpected = true;
      } else {
        fail(`Smoke test failed unexpectedly:\n${output}`);
      }
    }
    if (!failedAsExpected) {
      fail("Smoke test expected vue/require-v-for-key error on App.vue, but oxlint exited 0.");
    }
    console.log("Smoke test passed: native Vue template rule fired via packed binding.");
  } finally {
    rmSync(sandbox, { recursive: true, force: true });
  }
}

function publishPackages(mainDir, bindingDirs, opts) {
  const publishOrder = [...bindingDirs, { name: PACKAGE_NAME, dir: mainDir }];
  const extraFlags = opts.dryRun ? ["--dry-run"] : [];

  for (const pkg of publishOrder) {
    console.log(`\nPublishing ${pkg.name}@${opts.version}${opts.dryRun ? " (dry-run)" : ""}...`);
    execFileSync("npm", ["publish", "--access", "public", "--tag", opts.tag, ...extraFlags], {
      cwd: pkg.dir,
      stdio: "inherit",
    });
  }
}

const opts = parseArgs(process.argv.slice(2));
const artifactsDir = join(STAGE_ROOT, "artifacts");
const bindings = collectBindings(opts, artifactsDir);
const { mainDir, bindingDirs } = stagePackages(opts, bindings);
smokeTest(mainDir, bindingDirs);

console.log(`\nStaged ${bindingDirs.length + 1} packages in <${join(STAGE_ROOT, "npm")}>:`);
for (const pkg of [...bindingDirs, { name: PACKAGE_NAME, dir: mainDir }]) {
  console.log(`  - ${pkg.name}@${opts.version}`);
}

if (opts.command === "publish") {
  publishPackages(mainDir, bindingDirs, opts);
}
