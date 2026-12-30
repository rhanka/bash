import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { bundlePackage } from "../bundle.mjs";
import { components, readJson, repoRoot, run, toolBin, walk } from "../lib.mjs";
import { ABORT_PASSES, stripPanicData } from "../strip-panic-relocs.mjs";
import { definedFunctionCount, demangle, genericKey, readCoreSections, readFunctionNames } from "../wasm-sections.mjs";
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

const WASM_SYMBOL_TABLE = 8;
const WASM_SYMBOL_TYPE_FUNCTION = 0;
const WASM_SYMBOL_UNDEFINED = 0x10;
const WASM_SYMBOL_EXPLICIT_NAME = 0x40;
const UTF8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

class LinkingReader {
  constructor(bytes, offset, end) {
    this.bytes = bytes;
    this.offset = offset;
    this.end = end;
  }

  u8() {
    if (this.offset >= this.end) throw new Error("truncated field");
    return this.bytes[this.offset++];
  }

  u32() {
    let value = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = this.u8();
      if (shift === 28 && byte > 0x0f) throw new Error("invalid u32");
      value += (byte & 0x7f) * 2 ** shift;
      if (byte < 0x80) return value;
    }
  }

  chunk(size) {
    if (size > this.end - this.offset) throw new Error("truncated payload");
    const start = this.offset;
    this.offset += size;
    return new LinkingReader(this.bytes, start, this.offset);
  }

  string() {
    const { offset, end } = this.chunk(this.u32());
    return UTF8.decode(this.bytes.subarray(offset, end));
  }
}

function readLinkerAliases(wasm, linking, imports, end) {
  const reader = new LinkingReader(wasm, linking.payloadOffset, linking.end);
  if (reader.u32() !== 2) throw new Error("unsupported linking version");
  let symbols;
  while (reader.offset < reader.end) {
    const kind = reader.u8();
    const subsection = reader.chunk(reader.u32());
    if (kind !== WASM_SYMBOL_TABLE) continue;
    if (symbols) throw new Error("duplicate symbol table");
    symbols = subsection;
  }
  if (!symbols) throw new Error("missing symbol table");

  const aliases = new Map();
  const count = symbols.u32();
  for (let ordinal = 0; ordinal < count; ordinal++) {
    const kind = symbols.u8();
    const flags = symbols.u32();
    const undefinedSymbol = (flags & WASM_SYMBOL_UNDEFINED) !== 0;
    switch (kind) {
      case 1: // Data symbols always carry a name.
        symbols.string();
        if (!undefinedSymbol) {
          symbols.u32(); // Segment
          symbols.u32(); // Offset
          symbols.u32(); // Size
        }
        break;
      case 3: // Section symbol.
        symbols.u32();
        break;
      case WASM_SYMBOL_TYPE_FUNCTION:
      case 2: // Global
      case 4: // Tag
      case 5: { // Table
        const index = symbols.u32();
        // An undefined symbol without an explicit name uses its import name.
        const name = !undefinedSymbol || flags & WASM_SYMBOL_EXPLICIT_NAME ? symbols.string() : null;
        if (kind !== WASM_SYMBOL_TYPE_FUNCTION) break;
        if (index >= end || undefinedSymbol !== (index < imports)) {
          throw new Error(`invalid function symbol index ${index}`);
        }
        if (undefinedSymbol || !name) break;
        if (!aliases.has(index)) aliases.set(index, new Set());
        aliases.get(index).add(name);
        break;
      }
      default:
        throw new Error(`unknown symbol kind ${kind}`);
    }
  }
  if (symbols.offset !== symbols.end) throw new Error("trailing bytes in symbol table");
  return aliases;
}

function uleb(value) {
  const bytes = [];
  do {
    const low = value & 0x7f;
    value >>>= 7;
    bytes.push(value ? low | 0x80 : low);
  } while (value);
  return Buffer.from(bytes);
}

function functionNameSubsection(entries) {
  const parts = [uleb(entries.length)];
  for (const [index, name] of entries) {
    const bytes = Buffer.from(name);
    parts.push(uleb(index), uleb(bytes.length), bytes);
  }
  const payload = Buffer.concat(parts);
  return Buffer.concat([Buffer.from([1]), uleb(payload.length), payload]);
}

function nameCustomSection(subsections) {
  const payload = Buffer.concat([Buffer.from("\x04name"), ...subsections]);
  return Buffer.concat([Buffer.from([0]), uleb(payload.length), payload]);
}

function functionCounts(wasm, sections) {
  const core = new WebAssembly.Module(wasm);
  const imports = WebAssembly.Module.imports(core).filter(({ kind }) => kind === "function").length;
  return { imports, defined: definedFunctionCount(wasm, sections) };
}

function nameCoverage(entries, imports, defined) {
  let missingCount = 0;
  const missingSample = [];
  for (let index = imports; index < imports + defined; index++) {
    if (entries?.get(index)) continue;
    missingCount++;
    if (missingSample.length < 20) missingSample.push(index);
  }
  return { missingCount, missingSample };
}

function selectNameSection(wasm) {
  const { sections } = readCoreSections(wasm);
  const { imports, defined } = functionCounts(wasm, sections);
  const end = imports + defined;
  const existing = sections.find(({ customName }) => customName === "name");
  let existingNames;
  if (existing) {
    try {
      existingNames = readFunctionNames(wasm, sections);
      const identities = new Set();
      let outOfBounds = false;
      for (const [index, name] of existingNames) {
        if (index >= end) outOfBounds = true;
        else if (index >= imports && name) identities.add(name);
      }
      if (!outOfBounds && identities.size === defined) {
        return { bytes: existing.bytes, source: "name", defined };
      }
    } catch {
      // Fall back to linker symbols when the debug section has no usable function map.
    }
  }

  const linking = sections.filter(({ customName }) => customName === "linking");
  if (!linking.length) {
    const coverage = nameCoverage(existingNames, imports, defined);
    throw new Error(`missing linking section for pilot function names: ${JSON.stringify(coverage)}`);
  }
  if (linking.length !== 1) throw new Error("duplicate linking sections for pilot function names");
  let aliases;
  try {
    aliases = readLinkerAliases(wasm, linking[0], imports, end);
  } catch (error) {
    throw new Error(`malformed linking section for pilot function names: ${error.message}`, { cause: error });
  }
  const coverage = nameCoverage(aliases, imports, defined);
  if (coverage.missingCount) {
    throw new Error(`missing linker function name for defined index ${coverage.missingSample[0]}: ${JSON.stringify(coverage)}`);
  }

  // Use only raw names that identify one function. Choosing lexically among
  // those aliases keeps the result independent of symbol table order.
  const owners = new Map();
  for (const [index, names] of aliases) {
    for (const name of names) owners.set(name, owners.has(name) ? null : index);
  }
  const entries = [];
  for (let index = imports; index < end; index++) {
    const name = [...aliases.get(index)].sort().find((name) => owners.get(name) === index);
    if (!name) throw new Error(`ambiguous linker function names for defined index ${index}`);
    entries.push([index, name]);
  }
  return { bytes: nameCustomSection([functionNameSubsection(entries)]), source: "linking", defined };
}

/** Return the complete custom section, including its ID and size. */
export function extractNameSection(wasm) {
  return selectNameSection(wasm).bytes;
}

export function withNameSection(stubBytes, nameSection) {
  // Binaryen scans custom sections before decoding code, including after data.
  return Buffer.concat([stubBytes, nameSection]);
}

export function withoutNames(wasm) {
  const { header, sections } = readCoreSections(wasm);
  readFunctionNames(wasm, sections);
  return Buffer.concat([header, ...sections.filter(({ customName }) => customName !== "name").map(({ bytes }) => bytes)]);
}

// The pilot supplies complete raw names before optimization. Binaryen can
// create functions without explicit names, such as merge-similar-functions helpers.
export function fillSyntheticTwinNames(twin) {
  const { sections } = readCoreSections(twin);
  const entries = readFunctionNames(twin, sections);
  const { imports, defined: twinDefined } = functionCounts(twin, sections);
  const end = imports + twinDefined;
  const identities = new Set();
  for (const [index, name] of entries) {
    if (index >= end) throw new Error(`out-of-bounds function name index ${index}`);
    if (!name) throw new Error(`empty function name at index ${index}`);
    if (identities.has(name)) throw new Error(`duplicate function name ${JSON.stringify(name)} at index ${index}`);
    identities.add(name);
  }

  const missing = [];
  for (let index = imports; index < end; index++) {
    if (!entries.has(index)) missing.push(index);
  }
  const coverage = { twinDefined, syntheticCount: missing.length, missing };
  if (missing.length === 0) return { namedTwin: twin, ...coverage };
  if (missing.length === twinDefined) throw new Error(`optimizer twin has no named defined functions (${twinDefined} defined)`);
  for (const index of missing) {
    const name = `__wasm_opt_synth_${index}`;
    if (identities.has(name)) throw new Error(`synthetic function name collision: ${name}`);
    entries.set(index, name);
  }

  const section = sections.find(({ customName }) => customName === "name");
  const reader = new LinkingReader(twin, section.payloadOffset, section.end);
  const subsections = [];
  while (reader.offset < reader.end) {
    const start = reader.offset;
    const id = reader.u8();
    reader.chunk(reader.u32());
    subsections.push(id === 1
      ? functionNameSubsection([...entries].sort(([a], [b]) => a - b))
      : twin.subarray(start, reader.offset));
  }
  const namedTwin = Buffer.concat([
    twin.subarray(0, section.offset), nameCustomSection(subsections), twin.subarray(section.end),
  ]);
  return { namedTwin, ...coverage };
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
  return { entryManifest, manifest, plan, entrySource: renderSplitBrowserEntry(entryManifest) };
}

function registryTargets(module) {
  return new Set(module.elements.filter(({ tableIndex }) => tableIndex === 0)
    .flatMap(({ refs }) => refs.map(({ target }) => target)));
}

// CommandSpec.start and these two CmdFrame implementations only run after
// invoke_kernel_cmd has installed the command's mask. Use the optimized table
// and exact symbol owners to locate those boundaries.
export function guardedLaunches(module, names, config) {
  const table = registryTargets(module);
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

function importRecords(module) {
  const spaces = [module.functions, module.tables, module.memories, module.globals];
  return module.imports.map(({ from, name, kind, index }) => {
    const entry = spaces[kind][index];
    // Resolve the signature so equivalent cores can use different type indices.
    const descriptor = kind === 0 ? module.types[entry.typeIndex].signature : entry;
    return JSON.stringify([from, name, kind, descriptor]);
  }).sort();
}

export function assertMatchingKernelImports(control, feature) {
  assert.deepEqual(importRecords(feature), importRecords(control), "Feature kernel imports differ from control");
}

export function splitImportPolicy(module, groups) {
  // v132 with descriptive exports uses the original function label and the
  // generic names memory/table/global for shared state. Shared-state names can
  // collide with earlier exports and receive an export-count suffix.
  const kinds = ["function", "table", "memory", "global"];
  const existing = module.exports.map(({ name, kind, index }) => ({ name, kind: kinds[kind], index }));
  assert.ok(existing.every(({ name }) => !name.startsWith("lazy_")), "Unexpected splitter export prefix collision");
  const sharedState = existing.filter(({ kind }) => kind !== "function");
  const maxExports = module.exports.length + module.functions.length + module.globals.length +
    module.tables.length + module.memories.length;
  for (const kind of ["memory", "table", "global"]) {
    sharedState.push({ kind, name: `lazy_${kind}` });
    for (let index = module.exports.length; index < maxExports; index++) {
      sharedState.push({ kind, name: `lazy_${kind}_${index}` });
    }
  }
  const movable = new Set(groups.flatMap(({ labels }) => labels));
  // recoverNames labels only definitions. Binaryen v132 names the unnamed
  // function imports fimport$N and re-exports them from the primary on demand.
  const labelOf = (index) => index < module.functionImports ? `fimport$${index}` : `f${index - module.functionImports}`;
  return Object.fromEntries(groups.map(({ name, labels }) => {
    const targets = new Set(labels.flatMap((label) =>
      module.functions[module.functionImports + Number(label.slice(1))].edges
        .flatMap(({ target }) => target === undefined || movable.has(labelOf(target)) ? [] : [target])));
    return [name, [...sharedState, ...[...targets].map((target) => {
      const exported = existing.findLast(({ kind, index }) => kind === "function" && index === target);
      return exported ?? { kind: "function", name: `lazy_${labelOf(target)}` };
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
  const raw = readFileSync(wasm);
  const { bytes: nameSection, source: rawSource, defined: rawDefined } = selectNameSection(raw);
  let twin;
  const { wasm: release } = stripPanicData(raw, (bytes) => {
    writeFileSync(stub, withNameSection(bytes, nameSection));
    run(toolBin("binaryen"), [...ABORT_PASSES, ...wasmOpt.args, "-g", stub, "-o", optimized]);
    twin = readFileSync(optimized);
    return withoutNames(twin);
  });
  run(toolBin("wasm-tools"), ["validate", "--features", wasmOpt.features, optimized]);
  const { namedTwin, twinDefined, syntheticCount, missing } = fillSyntheticTwinNames(twin);
  const recovered = recoverNames(release, namedTwin);
  const module = decodeWasm(recovered.namedWasm);
  const table = registryTargets(module);
  console.log(`Pilot function names: ${JSON.stringify({
    rawSource, rawDefined, twinDefined, twinNamed: twinDefined - syntheticCount,
    syntheticCount, syntheticSample: missing.slice(0, 20),
    syntheticInRegistryTable0: missing.filter((index) => table.has(index)),
  })}`);
  return { ...recovered, module };
}

function copyInto(source, destination) {
  mkdirSync(dirname(destination), { recursive: true });
  copyFileSync(source, destination);
}

async function stageCandidate(stage, source, controlModule) {
  const config = loadGroups();
  const { namedWasm, map, module } = buildNamedKernel(stage);
  assertMatchingKernelImports(controlModule, module);
  console.log(`Pilot kernel imports: ${JSON.stringify({
    controlImports: controlModule.imports.length, featureImports: module.imports.length,
  })}`);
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
  const { entryManifest } = assembleSplitPack(config, split.audit, [ROOT_MONOLITH]);
  mkdirSync(assetsDir, { recursive: true });
  for (const { name } of split.audit) copyInto(join(split.stage, `${name}.wasm`), join(assetsDir, `${name}.wasm`));
  await bundlePackage({ ...options, splitBrowser: { outEntry: browserEntry, manifest: entryManifest } });
  rmSync(join(js, "node"), { recursive: true, force: true });
  const generated = walk(js, (file) => !file.endsWith(".wasm")).map((file) => relative(pkg, file));
  const { manifest, plan, entrySource } = assembleSplitPack(config, split.audit, [
    ROOT_MONOLITH, ...browserFiles, ...generated,
  ]);
  const code = readFileSync(browserEntry, "utf8");
  validateLiteralBrowserAssets(code, entryManifest);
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
  // The split browser binding supplies the same intrinsics as the control loader.
  const controlModule = decodeWasm(readFileSync(join(controlSource, "dist/js/kernel/kernel.core.wasm")));
  const pilot = await stageCandidate(stage, currentSource, controlModule);
  assertReleaseSnapshot(currentSource, currentSnapshot);
  assertReleaseSnapshot(controlSource, baseline);
  return { entries: { control, pilot }, baseline, currentSnapshot };
}
