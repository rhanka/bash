import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { bundlePackage } from "../bundle.mjs";
import { components, readJson, repoRoot, run, toolBin, walk } from "../lib.mjs";
import { ABORT_PASSES, stripPanicData } from "../strip-panic-relocs.mjs";
import { demangle, genericKey, readCoreSections } from "../wasm-sections.mjs";
import { assertReleaseSnapshot, defaultReleasePaths, releaseSnapshot } from "./ci.mjs";
import { decodeWasm } from "./decode.mjs";
import { renderSplitBrowserEntry, validateLiteralBrowserAssets } from "./entries.mjs";
import { computeClosures } from "./graph.mjs";
import { loadGroups } from "./groups.mjs";
import { createSplitManifest } from "./manifest.mjs";
import { recoverNames } from "./names.mjs";
import { buildSplitPackPlan, ROOT_MONOLITH } from "./pack.mjs";
import { splitModules } from "./split.mjs";
import { splitBrowserManifestOf, splitEntryPaths, writeStageManifest } from "./stage.mjs";
import { validateSplitPack } from "./validate-pack.mjs";

const ABI_REVISION = 1;
const SPLIT_DIR = "dist/js/split";
const PROFILE_SYMBOL = /__(?:write_profile|llvm_profile|cyg_profile|wasm_split_profile)|\bprofile-memory\b/;
const PRIVATE_CARRIER = /^__(?:take_module_(?:mask|epoch)|modules_installed)$/;

function withoutNames(wasm) {
  const { header, sections } = readCoreSections(wasm);
  return Buffer.concat([header, ...sections.filter(({ customName }) => customName !== "name").map(({ bytes }) => bytes)]);
}

export function assertUninstrumented(files, { control = false } = {}) {
  for (const [name, bytes] of files) {
    if (name.endsWith(".wasm")) {
      const module = decodeWasm(bytes);
      const symbols = [...module.exports.map(({ name }) => name),
        ...module.imports.flatMap(({ name, from }) => [name, from])];
      assert.ok(!symbols.some((name) => PROFILE_SYMBOL.test(name)), `Instrumentation in ${name}`);
      if (control) assert.ok(!symbols.some((name) => PRIVATE_CARRIER.test(name)), `Split carrier in ${name}`);
    } else if (/\.[cm]?js$/.test(name)) {
      assert.doesNotMatch(bytes.toString("utf8"), PROFILE_SYMBOL, `Instrumentation in ${name}`);
    }
  }
}

export function assembleSplitPack(config, audit, files) {
  const urls = Object.fromEntries(audit.map(({ name }) => [name, `https://pilot.invalid/split/${name}.wasm`]));
  const { buildId } = createSplitManifest(audit, { urls, abiRevision: ABI_REVISION });
  const entryManifest = splitBrowserManifestOf(config, audit, { buildId, abiRevision: ABI_REVISION });
  const assets = Object.fromEntries(Object.entries(entryManifest.assets).map(([name, asset]) =>
    [name, { ...asset, file: `${name}.wasm` }]));
  const manifest = { ...entryManifest, assets };
  const splitFiles = Object.values(assets).map(({ file }) => `${SPLIT_DIR}/${file}`);
  const plan = buildSplitPackPlan({ files, splitDir: SPLIT_DIR, splitFiles, manifest });
  return { manifest, plan, entrySource: renderSplitBrowserEntry(manifest) };
}

// CommandSpec.start and these two CmdFrame implementations only run after
// invoke_kernel_cmd has installed the command's mask. Use the optimized table
// and exact symbol owners to locate those boundaries.
export function guardedLaunches(module, names, config) {
  const table = new Set(module.elements.filter(({ tableIndex }) => tableIndex === 0)
    .flatMap(({ refs }) => refs.map(({ target }) => target)));
  return config.groups.flatMap(({ commands: [command] }) => {
    const owner = `sentropic_bash_kernel::cmd::cmd_${command}`;
    const startName = command === "jq" ? `${owner}::cli::start` : `${owner}::start`;
    const start = [];
    const methods = [];
    for (const index of table) {
      const name = genericKey(demangle(names[index]));
      if (name === startName) start.push({ command, index });
      if (name.startsWith(`<${owner}::`) && / as .*::CmdFrame>::/.test(name)) {
        methods.push({ command, index });
      }
    }
    assert.equal(start.length, 1, `Expected one guarded ${command} start in the optimized registry table`);
    return [...start, ...methods];
  });
}

function splitImportPolicy(module, groups) {
  // v132 with descriptive exports uses the original function label and the
  // generic names memory/table/global for shared state. Globals can collide
  // with earlier exports and receive an export-count suffix.
  const kinds = ["function", "table", "memory", "global"];
  const existing = module.exports.map(({ name, kind, index }) => ({ name, kind: kinds[kind], index }));
  assert.ok(existing.every(({ name }) => !name.startsWith("lazy_")), "Unexpected splitter export prefix collision");
  const sharedState = existing.filter(({ kind }) => kind !== "function");
  for (const kind of ["memory", "table", "global"]) sharedState.push({ kind, name: `lazy_${kind}` });
  const maxExports = module.exports.length + module.functions.length + module.globals.length +
    module.tables.length + module.memories.length;
  for (let index = module.exports.length; index < maxExports; index++) {
    sharedState.push({ kind: "global", name: `lazy_global_${index}` });
  }
  const movable = new Set(groups.flatMap(({ labels }) => labels));
  const labelOf = (index) => `f${index - module.functionImports}`;
  return Object.fromEntries(groups.map(({ name, labels }) => {
    const targets = new Set(labels.flatMap((label) =>
      module.functions[module.functionImports + Number(label.slice(1))].edges
        .flatMap(({ target }) => target === undefined || movable.has(labelOf(target)) ? [] : [target])));
    return [name, [...sharedState, ...[...targets].flatMap((target) => {
      const exports = existing.filter(({ kind, index }) => kind === "function" && index === target);
      return exports.length ? exports : [{ kind: "function", name: `lazy_${labelOf(target)}` }];
    })]];
  }));
}

function buildNamedKernel(stage) {
  const target = join(stage, "split-target");
  const wasm = join(target, "wasm32-wasip2", "release", "sentropic_bash_kernel.wasm");
  const { wasmOpt } = components().kernel;
  const rustflags = [
    "-C link-self-contained=no", "-C link-arg=--no-entry", "-C link-arg=--skip-wit-component",
    `--remap-path-prefix=${repoRoot}=.`, "-C link-arg=--emit-relocs",
  ].join(" ");
  run("cargo", ["build", "--release", "--locked", "--offline", "--target", "wasm32-wasip2",
    "-p", "sentropic-bash-kernel", "--features", "split-loader"], {
    cwd: repoRoot, stdio: "inherit",
    env: { ...process.env, LC_ALL: "C", TZ: "UTC", CARGO_TARGET_DIR: target,
      CARGO_PROFILE_RELEASE_STRIP: "none", RUSTFLAGS: rustflags, CARGO_ENCODED_RUSTFLAGS: undefined },
  });
  const stub = join(stage, "stub.wasm");
  const optimized = join(stage, "optimized.wasm");
  let twin;
  const { wasm: release } = stripPanicData(readFileSync(wasm), (bytes) => {
    writeFileSync(stub, bytes);
    run(toolBin("binaryen"), [...ABORT_PASSES, ...wasmOpt.args, "-g", stub, "-o", optimized]);
    twin = readFileSync(optimized);
    return withoutNames(twin);
  });
  run(toolBin("wasm-tools"), ["validate", "--features", wasmOpt.features, optimized]);
  return recoverNames(release, twin);
}

function copyInto(source, destination) {
  mkdirSync(dirname(destination), { recursive: true });
  copyFileSync(source, destination);
}

async function stageCandidate(stage, source) {
  const config = loadGroups();
  const { namedWasm, map } = buildNamedKernel(stage);
  const module = decodeWasm(namedWasm);
  assert.equal(module.functionImports, 0, "Unexpected imports in the feature kernel");
  assert.ok(!Object.values(map.names).some((name) => PROFILE_SYMBOL.test(name)), "Instrumented feature kernel");
  const verifiedLaunches = guardedLaunches(module, map.names, config);
  const { groups, guarded } = computeClosures(namedWasm, {
    config, names: map.names, verifiedLaunches, guardedRegistry: true,
  });
  for (const group of groups) {
    assert.ok(guarded.some(({ family }) => family === group.name), `No guarded entry retained for ${group.name}`);
    console.log(`${group.name}: ${group.labels.length} functions, ${group.afterBytes} code bytes`);
  }
  const split = splitModules({
    namedWasm, groups, stageDirectory: stage, requireWasmTools: true, descriptiveExports: true,
    allowedImports: splitImportPolicy(module, groups),
  });

  const pkg = join(stage, "candidate");
  const js = join(pkg, "dist/js");
  const { browserEntry, assetsDir } = splitEntryPaths(js);
  const browser = join(source, "host/browser.js");
  const outBrowser = join(js, "browser.js");
  // Emit with the normal first-party bundler. Stage only the browser package.
  // The scratch Node outputs are needed by bundlePackage's shared-closure pass.
  const scratch = join(stage, "bundle");
  const options = {
    root: source, browserEntry: browser, indexEntry: join(source, "host/index.js"),
    loadEntry: join(source, "host/node/load.js"), outBrowser, outShared: join(js, "shared.js"),
    outIndex: join(scratch, "index.js"), outLoad: join(scratch, "node/load.js"), deferNodeAdapters: true,
    urls: { browser: [["../dist/js/kernel/kernel.core.wasm", "./kernel/kernel.core.wasm"]] },
  };
  const browserFiles = ["package.json", "README.md", "LICENSE"];
  const { manifest } = assembleSplitPack(config, split.audit, [ROOT_MONOLITH]);
  mkdirSync(assetsDir, { recursive: true });
  for (const { name } of split.audit) copyInto(join(split.stage, `${name}.wasm`), join(assetsDir, `${name}.wasm`));
  await bundlePackage({ ...options, splitBrowser: { outEntry: browserEntry, manifest } });
  rmSync(join(js, "node"), { recursive: true, force: true });
  const generated = walk(js, (file) => !file.endsWith(".wasm")).map((file) => relative(pkg, file));
  const { plan, entrySource } = assembleSplitPack(config, split.audit, [ROOT_MONOLITH, ...browserFiles, ...generated]);
  const code = readFileSync(browserEntry, "utf8");
  validateLiteralBrowserAssets(code, manifest);
  assert.equal(code, entrySource);
  for (const file of ["README.md", "LICENSE"]) copyInto(join(source, file), join(pkg, file));
  writeFileSync(join(pkg, "package.json"), JSON.stringify({
    name: "@sentropic/bash", private: true, type: "module",
    exports: { "./browser": "./dist/js/browser-split.js" },
  }) + "\n");
  validateSplitPack(pkg, { splitDir: SPLIT_DIR, manifest, expectedFiles: plan.files });
  assertUninstrumented(walk(js).map((path) => [path, readFileSync(path)]));
  writeStageManifest("split-pack.json", { ...plan, manifest }, stage);
  return browserEntry;
}

export async function buildPilot(stage, controlSource, currentSource) {
  for (const root of [controlSource, currentSource]) {
    run(process.execPath, ["tools/build.mjs", "--component", "kernel"], { cwd: root, stdio: "inherit" });
    rmSync(join(root, "dist/target"), { recursive: true, force: true });
  }
  const shippedPaths = [...new Set([...defaultReleasePaths(controlSource).filter((path) => path !== "dist"),
    ...readJson(join(controlSource, "package.json")).files])];
  const baseline = releaseSnapshot(controlSource, shippedPaths);
  assert.ok(Object.values(baseline).every((value) => value !== null), "Missing shipped file in the base build");
  assertReleaseSnapshot(currentSource, baseline);
  const currentSnapshot = releaseSnapshot(currentSource);
  const control = join(controlSource, "dist/js/browser.js");
  assertUninstrumented(shippedPaths.filter((path) => /\.(?:js|wasm)$/.test(path))
    .map((path) => [path, readFileSync(join(controlSource, path))]), { control: true });
  const pilot = await stageCandidate(stage, currentSource);
  assertReleaseSnapshot(currentSource, currentSnapshot);
  assertReleaseSnapshot(controlSource, baseline);
  return { entries: { control, pilot }, baseline, currentSnapshot };
}
