import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { brotliCompressSync, gunzipSync, gzipSync } from "node:zlib";
import { createAssetResolver } from "../../host/lazy/assets.js";
import { repoRoot, sha256 } from "../../tools/lib.mjs";
import { stripPanicData } from "../../tools/strip-panic-relocs.mjs";
import { readCoreSections, readFunctionNames } from "../../tools/wasm-sections.mjs";
import { assertReleaseSnapshot, releaseSnapshot } from "../../tools/lazy/ci.mjs";
import { decodeWasm } from "../../tools/lazy/decode.mjs";
import { computeClosures } from "../../tools/lazy/graph.mjs";
import { loadGroups } from "../../tools/lazy/groups.mjs";
import { recoverNames } from "../../tools/lazy/names.mjs";
import { ROOT_MONOLITH } from "../../tools/lazy/pack.mjs";
import {
  assembleSplitPack, assertMatchingKernelImports, assertUninstrumented, extractNameSection,
  fillSyntheticTwinNames, guardedLaunches, splitImportPolicy, withNameSection, withoutNames,
} from "../../tools/lazy/pilot-build.mjs";
import {
  assetBreakdown, collectRun, compressedAsset, graphSizes, manifestBreakdown, newEvidence, trip,
} from "../../tools/lazy/pilot-ci.mjs";
import { runPilotGate } from "../../tools/lazy/pilot.mjs";
import { validateSplitPack } from "../../tools/lazy/validate-pack.mjs";

function scratch(t) {
  const parent = join(repoRoot, "tmp");
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(join(parent, "pilot-ci-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return root;
}

const wasmText = (name) => [Buffer.byteLength(name), ...Buffer.from(name)];
const wasmSection = (id, payload) => {
  const size = payload.length;
  assert.ok(size < 16384, "fixture supports at most two bytes of section length");
  const length = size < 128 ? [size] : [(size & 0x7f) | 0x80, size >>> 7];
  return [id, ...length, ...payload];
};
const customSection = (name, payload) => wasmSection(0, [...wasmText(name), ...payload]);
const functionSymbol = (index, name) => [0, 0, index, ...wasmText(name)];
const linkingSection = (symbols) => customSection("linking", [2, ...wasmSection(8, [symbols.length, ...symbols.flat()])]);
const moduleName = wasmSection(0, wasmText("pilot"));
const functionNamesSection = (entries) => customSection("name", [
  ...moduleName,
  ...wasmSection(1, [entries.length, ...entries.flatMap(([index, name]) => [index, ...wasmText(name)])]),
]);
const readNames = (wasm) => readFunctionNames(wasm, readCoreSections(wasm).sections);
const panic = "_ZN4core9panicking5panicE";

function pilotCore(...customSections) {
  // One function import followed by two definitions. Empty relocation vectors
  // target code and data, as required by stripPanicData.
  return Buffer.from([
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...wasmSection(1, [1, 0x60, 0, 0]),
    ...wasmSection(2, [1, ...wasmText("env"), ...wasmText("call"), 0, 0]),
    ...wasmSection(3, [2, 0, 0]),
    ...wasmSection(5, [1, 0, 1]),
    ...wasmSection(10, [2, 4, 0, 1, 0, 0x0b, 2, 0, 0x0b]),
    ...wasmSection(11, [0]),
    ...customSection("reloc.CODE", [4, 0]),
    ...customSection("reloc.DATA", [5, 0]),
    ...customSections.flat(),
  ]);
}

test("requires the feature kernel to preserve the complete control import interface", () => {
  const fn = (type, from = "host", name = "call") => [...wasmText(from), ...wasmText(name), 0, type];
  const state = (name, kind, descriptor) => [...wasmText("host"), ...wasmText(name), kind, ...descriptor];
  const table = state("table", 1, [0x70, 1, 1, 2]);
  const memory = state("memory", 2, [1, 1, 2]);
  const global = state("global", 3, [0x7f, 0]);
  const empty = [0x60, 0, 0];
  const returnsI32 = [0x60, 0, 1, 0x7f];
  const core = (imports, types = [empty, returnsI32]) => decodeWasm(Buffer.from([
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...wasmSection(1, [types.length, ...types.flat()]),
    ...wasmSection(2, [imports.length, ...imports.flat()]),
  ]));

  const control = core([fn(0), table, memory, global]);
  assertMatchingKernelImports(control, core([memory, global, fn(1), table], [returnsI32, empty]));
  for (const imports of [
    [fn(0), table, memory, global, fn(0, "host", "extra")],
    [fn(0), table, memory, global, fn(0)],
    [table, memory, global],
    [fn(0, "other"), table, memory, global],
    [fn(0, "host", "other"), table, memory, global],
    [state("call", 3, [0x7f, 0]), table, memory, global],
    [fn(1), table, memory, global],
    [fn(0), state("table", 1, [0x6f, 1, 1, 2]), memory, global],
    [fn(0), table, state("memory", 2, [1, 1, 3]), global],
    [fn(0), table, memory, state("global", 3, [0x7f, 1])],
  ]) {
    assert.throws(() => assertMatchingKernelImports(control, core(imports)), /Feature kernel imports differ from control/);
  }
});

test("only allows a host function re-export for the secondary that calls it", () => {
  const module = decodeWasm(Buffer.from([
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...wasmSection(1, [1, 0x60, 0, 0]),
    ...wasmSection(2, [1, ...wasmText("host"), ...wasmText("call"), 0, 0]),
    ...wasmSection(3, [2, 0, 0]),
    ...wasmSection(10, [2, 4, 0, 0x10, 0, 0x0b, 2, 0, 0x0b]),
  ]));
  const groups = [{ name: "m-jq", labels: ["f0"] }, { name: "m-yq", labels: ["f1"] }];
  const functions = (entries) => entries.filter(({ kind }) => kind === "function");
  const policy = splitImportPolicy(module, groups);
  assert.deepEqual(functions(policy["m-jq"]), [{ kind: "function", name: "lazy_fimport$0" }]);
  assert.deepEqual(functions(policy["m-yq"]), []);

  module.exports.push({ name: "first", kind: 0, index: 0 }, { name: "last", kind: 0, index: 0 });
  assert.deepEqual(functions(splitImportPolicy(module, groups)["m-jq"]), [
    { kind: "function", name: "last", index: 0 },
  ]);
});

test("allows only Binaryen's bounded shared-state export names", () => {
  const module = {
    exports: [{ name: "first", kind: 0, index: 0 }, { name: "last", kind: 0, index: 0 }],
    functionImports: 0,
    functions: [{ edges: [] }],
    memories: [{}],
    tables: [{}],
    globals: [{}],
  };
  const policy = splitImportPolicy(module, [{ name: "m-jq", labels: ["f0"] }]);
  assert.deepEqual(new Set(policy["m-jq"].map(({ kind, name }) => `${kind}:${name}`)), new Set(
    ["memory", "table", "global"].flatMap((kind) =>
      ["", "_2", "_3", "_4", "_5"].map((suffix) => `${kind}:lazy_${kind}${suffix}`)),
  ));
});

test("preserves the existing name section across panic stubbing and strips it from the release", () => {
  const section = functionNamesSection([[1, "original"], [2, "other"]]);
  const raw = pilotCore(linkingSection([functionSymbol(1, panic), functionSymbol(2, "other")]), section);
  const names = extractNameSection(raw);
  assert.deepEqual(names, Buffer.from(section));
  let twin;
  const { wasm: release, stats } = stripPanicData(raw, (stub) => {
    assert.ok(readCoreSections(stub).sections.every(({ id }) => id !== 0));
    twin = withNameSection(stub, names);
    assert.deepEqual(twin.subarray(0, stub.length), stub);
    assert.deepEqual(twin.subarray(stub.length), names);
    assert.deepEqual(readNames(twin), readNames(raw));
    return withoutNames(twin);
  });
  assert.equal(stats.helpers, 1);
  assert.ok(readCoreSections(release).sections.every(({ id }) => id !== 0));
  assert.deepEqual(recoverNames(release, twin).map.names, { 1: "original", 2: "other" });
  assert.throws(() => stripPanicData(raw, (stub) => withNameSection(stub, names)), /section name survived/);
});

test("falls back to linker names when the existing function map has a missing or empty name", () => {
  const linking = linkingSection([functionSymbol(1, panic), functionSymbol(2, "other")]);
  for (const entries of [[[1, "debug"]], [[1, "debug"], [2, ""]]]) {
    const raw = pilotCore(linking, functionNamesSection(entries));
    assert.deepEqual(readNames(raw), new Map(entries));
    const names = extractNameSection(raw);
    assert.deepEqual(readNames(withNameSection(pilotCore(), names)), new Map([[1, panic], [2, "other"]]));
  }
});

test("falls back to linker names when two defined functions share an existing name", () => {
  const entries = [[1, "same"], [2, "same"]];
  const linking = linkingSection([functionSymbol(1, panic), functionSymbol(2, "other")]);
  const raw = pilotCore(linking, functionNamesSection(entries));
  assert.deepEqual(readNames(raw), new Map(entries));
  const names = extractNameSection(raw);
  assert.deepEqual(readNames(withNameSection(pilotCore(), names)), new Map([[1, panic], [2, "other"]]));
});

test("synthesizes sorted raw function names from linker symbols with deterministic aliases", () => {
  const symbols = [
    functionSymbol(1, "z_alias"),
    [0, 0x10, 0], // Implicit import name.
    [0, 0x50, 0, ...wasmText("explicit_import")],
    [1, 0, ...wasmText("data"), 0, 0, 1],
    [1, 0x10, ...wasmText("undefined_data")],
    [2, 0x40, 0, ...wasmText("global")],
    [3, 0, 4],
    [4, 0x10, 0],
    [5, 0, 0, ...wasmText("table")],
    functionSymbol(2, "béta"),
    functionSymbol(1, panic),
    functionSymbol(1, panic),
    functionSymbol(1, "00_shared"),
    functionSymbol(2, "00_shared"),
  ];
  const raw = pilotCore(linkingSection(symbols));
  const names = extractNameSection(raw);
  assert.deepEqual(readNames(withNameSection(raw, names)), new Map([[1, panic], [2, "béta"]]));
  assert.deepEqual(extractNameSection(pilotCore(linkingSection(symbols.toReversed()))), names);
  assert.deepEqual(extractNameSection(pilotCore(linkingSection(symbols), customSection("name", moduleName))), names);
});

test("rejects absent, malformed, incomplete, or ambiguous linker names", () => {
  const a = functionSymbol(1, "same");
  const b = functionSymbol(2, "same");
  assert.throws(() => extractNameSection(pilotCore()), /missing linking section/);
  assert.throws(() => extractNameSection(pilotCore(customSection("linking", [2]))), /missing symbol table/);
  assert.throws(() => extractNameSection(pilotCore(customSection("linking", [2, 8, 8, 1]))), /truncated payload/);
  assert.throws(() => extractNameSection(pilotCore(linkingSection([[7, 0]]))), /unknown symbol kind 7/);
  assert.throws(() => extractNameSection(pilotCore(linkingSection([functionSymbol(3, "outside")]))), /invalid function symbol index 3/);
  const incomplete = pilotCore(linkingSection([a, functionSymbol(2, "")]), functionNamesSection([[1, "debug"]]));
  assert.throws(() => extractNameSection(incomplete),
    /missing linker function name for defined index 2: \{"missingCount":1,"missingSample":\[2\]\}/);
  assert.throws(() => extractNameSection(pilotCore(linkingSection([a, b]))), /ambiguous linker function names for defined index 1/);
});

test("rejects an optimizer twin without function name subsection 1", () => {
  const raw = pilotCore(linkingSection([functionSymbol(1, panic), functionSymbol(2, "other")]));
  assert.throws(() => stripPanicData(raw, withoutNames), /expected exactly one name custom section in the twin/);
  const moduleOnly = Buffer.from(customSection("name", moduleName));
  assert.throws(() => stripPanicData(raw, (stub) => withoutNames(withNameSection(stub, moduleOnly))),
    /missing function name subsection 1/);
});

test("fills only absent defined function names and preserves the rest of the optimized twin", () => {
  const core = Buffer.from([
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...wasmSection(1, [1, 0x60, 0, 0]),
    ...wasmSection(2, [2,
      ...wasmText("env"), ...wasmText("first"), 0, 0,
      ...wasmText("env"), ...wasmText("second"), 0, 0,
    ]),
    ...wasmSection(3, [4, 0, 0, 0, 0]),
    ...wasmSection(10, [4, 2, 0, 0x0b, 2, 0, 0x0b, 2, 0, 0x0b, 2, 0, 0x0b]),
  ]);
  const metadata = Buffer.from(customSection("metadata", [0x80, 0xff]));
  const release = Buffer.concat([core, metadata]);
  const twin = Buffer.concat([withNameSection(core, Buffer.from(functionNamesSection([
    [0, "env.first"], [3, "béta::keep"], [5, "_ZN4core3runE"],
  ]))), metadata]);
  const expected = [
    [0, "env.first"], [2, "__wasm_opt_synth_2"], [3, "béta::keep"],
    [4, "__wasm_opt_synth_4"], [5, "_ZN4core3runE"],
  ];

  const { namedTwin, syntheticCount, missing } = fillSyntheticTwinNames(twin);
  assert.equal(syntheticCount, 2);
  assert.deepEqual(missing, [2, 4]);
  assert.deepEqual([...readNames(namedTwin)], expected);
  assert.deepEqual(namedTwin, Buffer.concat([core, Buffer.from(functionNamesSection(expected)), metadata]));
  assert.deepEqual(withoutNames(namedTwin), release);
  assert.throws(() => recoverNames(release, twin), /missing function name for defined index 2/);
  assert.deepEqual(recoverNames(release, namedTwin).map.names, Object.fromEntries(expected.slice(1)));
});

test("rejects synthetic name collisions with existing import or definition names", () => {
  for (const entries of [
    [[0, "__wasm_opt_synth_2"], [1, "keep"]],
    [[1, "__wasm_opt_synth_2"]],
  ]) {
    assert.throws(() => fillSyntheticTwinNames(pilotCore(functionNamesSection(entries))),
      /synthetic function name collision: __wasm_opt_synth_2/);
  }
});

test("rejects wholesale loss of defined names even when an import remains named", () => {
  for (const entries of [[], [[0, "env.call"]]]) {
    assert.throws(() => fillSyntheticTwinNames(pilotCore(functionNamesSection(entries))),
      /optimizer twin has no named defined functions \(2 defined\)/);
  }
});

test("rejects invalid existing twin names", () => {
  for (const [entries, error] of [
    [[[1, "keep"], [2, ""]], /empty function name at index 2/],
    [[[1, "same"], [2, "same"]], /duplicate function name "same" at index 2/],
    [[[1, "keep"], [3, "outside"]], /out-of-bounds function name index 3/],
  ]) {
    assert.throws(() => fillSyntheticTwinNames(pilotCore(functionNamesSection(entries))), error);
  }
});

test("leaves an already-complete optimized twin untouched", () => {
  const twin = pilotCore(functionNamesSection([[1, "first"], [2, "second"]]));
  const { namedTwin, syntheticCount, missing } = fillSyntheticTwinNames(twin);
  assert.equal(namedTwin, twin);
  assert.equal(syntheticCount, 0);
  assert.deepEqual(missing, []);
});

test("builds a content-bound browser manifest and validates the staged pack", (t) => {
  const root = scratch(t);
  const wasm = Buffer.from("0061736d01000000", "hex");
  const audit = ["primary", "m-jq", "m-yq"].map((name, index) => ({
    name, byteLength: wasm.length, sha256: sha256(wasm),
    imports: index ? [{ module: "primary", name: "table", kind: "table" }] : [],
    dispatchImport: index ? "table" : undefined,
    exports: [], patchRanges: index ? [{ table: 0, start: index, count: 1 }] : [],
  }));
  const config = loadGroups();
  const files = [ROOT_MONOLITH, "dist/js/browser-split.js", "package.json"];
  const { entryManifest, manifest, plan, entrySource } = assembleSplitPack(config, audit, files);
  const { assets, installer } = entryManifest;
  const literal = entrySource.match(/^const manifest = (.+);$/m);
  assert.ok(literal, "Expected a manifest literal in the browser entry");
  const embeddedManifest = JSON.parse(literal[1]);
  assert.deepEqual(embeddedManifest.assets["m-jq"].imports, ["ttable"]);
  assert.deepEqual(embeddedManifest.installer.groups, installer.groups.map(({ imports, ...group }) => group));
  const validateResolverManifest = (candidate) => createAssetResolver(
    Object.values(candidate.assets).map((asset, index) => ({ ...asset, url: `https://split.invalid/${index}` })),
    { fetch: async () => new Response() },
  );
  assert.doesNotThrow(() => validateResolverManifest(entryManifest));
  assert.throws(() => validateResolverManifest(embeddedManifest), /Invalid asset record/);
  assert.throws(() => validateResolverManifest(manifest), /Invalid asset fields/);
  assert.deepEqual(manifest.installer.groups[0].imports, assets["m-jq"].imports);
  assert.match(assets.primary.buildId, /^[a-f0-9]{64}$/);
  assert.equal(assets["m-jq"].buildId, assets.primary.buildId);
  assert.deepEqual(assets["m-yq"].dependencies, [assets["m-jq"].id]);
  assert.deepEqual(installer.groups.map(({ mask }) => mask), [1, 3]);
  assert.ok(!plan.files.includes(ROOT_MONOLITH));
  assert.throws(() => assembleSplitPack(config, audit.slice(1), files), /audited asset/);

  mkdirSync(join(root, plan.splitDir), { recursive: true });
  for (const file of plan.splitFiles) writeFileSync(join(root, file), wasm);
  writeFileSync(join(root, "dist/js/browser-split.js"), entrySource);
  writeFileSync(join(root, "package.json"), "{}");
  const verify = () => validateSplitPack(root, { splitDir: plan.splitDir, manifest, expectedFiles: plan.files });
  assert.ok(verify().ok);
  writeFileSync(join(root, plan.splitFiles[0]), Buffer.alloc(wasm.length));
  assert.throws(verify, /SHA-256 mismatch/);
});

test("release snapshot rejects shipped metadata, bytes and output tree changes", (t) => {
  const root = scratch(t);
  writeFileSync(join(root, "package.json"), '{"files":["dist/main.js","types/"]}');
  writeFileSync(join(root, "README.md"), "release");
  writeFileSync(join(root, "LICENSE"), "license");
  mkdirSync(join(root, "dist"));
  mkdirSync(join(root, "types"));
  writeFileSync(join(root, "dist/main.js"), "main");
  writeFileSync(join(root, "types/index.d.ts"), "declaration");
  const snapshot = releaseSnapshot(root);
  assertReleaseSnapshot(root, snapshot);
  writeFileSync(join(root, "dist/other.js"), "stray file");
  assert.throws(() => assertReleaseSnapshot(root, snapshot), /changed: dist/);
  rmSync(join(root, "dist/other.js"));
  writeFileSync(join(root, "types/index.d.ts"), "changed");
  assert.throws(() => assertReleaseSnapshot(root, snapshot), /changed: types/);
  writeFileSync(join(root, "types/index.d.ts"), "declaration");
  writeFileSync(join(root, "README.md"), "changed");
  assert.throws(() => assertReleaseSnapshot(root, snapshot), /changed: README/);
});

test("guarded table cuts retain real launches and reject absent attestations", () => {
  // Three () -> () functions. f0 is an exported indirect caller; the table
  // points to f1 and f2, the guarded launches.
  const wasm = Buffer.from("0061736d01000000" +
    "010401600000030403000000040401700002070501016600000908010041000b020102" +
    "0a0f03070041001100000b02000b02000b", "hex");
  assert.ok(WebAssembly.validate(wasm));
  const config = loadGroups();
  const names = {
    1: "sentropic_bash_kernel::cmd::cmd_jq::cli::start",
    2: "sentropic_bash_kernel::cmd::cmd_yq::start",
  };
  const verifiedLaunches = guardedLaunches(decodeWasm(wasm), names, config);
  const symbols = Object.entries(names).map(([index, name]) => {
    const path = name.split("::").map((part) => part.length + part).join("");
    return functionSymbol(Number(index), `_ZN${path}E`);
  });
  const linked = Buffer.concat([wasm, Buffer.from(linkingSection([functionSymbol(0, "entry"), ...symbols]))]);
  const { map } = recoverNames(wasm, withNameSection(wasm, extractNameSection(linked)));
  assert.deepEqual(guardedLaunches(decodeWasm(wasm), map.names, config), verifiedLaunches);
  const result = computeClosures(wasm, { config, names, verifiedLaunches, guardedRegistry: true });
  assert.deepEqual(result.groups.map(({ labels }) => labels), [["f1"], ["f2"]]);
  assert.deepEqual(computeClosures(wasm, { config, names, verifiedLaunches }).guarded, []);
  const partialTwin = withNameSection(wasm, Buffer.from(functionNamesSection([[1, names[1]]])));
  const { namedTwin } = fillSyntheticTwinNames(partialTwin);
  const { map: partialMap } = recoverNames(wasm, namedTwin);
  assert.equal(partialMap.names[2], "__wasm_opt_synth_2");
  assert.throws(() => guardedLaunches(decodeWasm(wasm), partialMap.names, config), /one guarded yq start/);
  assert.throws(() => computeClosures(wasm, {
    config, names, verifiedLaunches: [{ command: "jq", index: 0 }], guardedRegistry: true,
  }), /absent from the static table/);
});

test("instrumentation scan finds injected markers", () => {
  const wasm = Buffer.from("0061736d0100000001040160000003020100" +
    "0713010f5f5f77726974655f70726f66696c6500000a040102000b", "hex");
  assert.ok(WebAssembly.validate(wasm));
  assert.throws(() => assertUninstrumented([["app.wasm", wasm]]), /Instrumentation/);
  assert.throws(() => assertUninstrumented([["app.js", Buffer.from("globalThis.__write_profile")]]), /Instrumentation/);
});

test("graph bytes sum compressed payloads once and reject a partial eager graph", () => {
  const bytes = Buffer.from("pilot asset ".repeat(32));
  const asset = compressedAsset(bytes, "text/javascript");
  assert.deepEqual(gunzipSync(asset.body), bytes);
  const files = new Map([["/index.html", asset], ["/wasm", asset]]);
  const total = new Set(files.keys());
  const brotli = brotliCompressSync(bytes).length;
  assert.deepEqual(graphSizes(files, new Set(["/index.html"]), total), {
    gzip: { eagerBytes: asset.body.length, totalBytes: 2 * asset.body.length },
    brotli: { eagerBytes: brotli, totalBytes: 2 * brotli },
  });
  assert.throws(() => graphSizes(files, new Set(["/not-built"]), total), /absent/);
});

function expectedByteSizes(bytes) {
  return { rawBytes: Buffer.byteLength(bytes), gzipBytes: gzipSync(bytes, { level: 9 }).length,
    brotliBytes: brotliCompressSync(bytes).length };
}

test("breaks down the embedded manifest by asset and installer group", () => {
  const name = "dispatch;étable";
  const hint = `t${name}`;
  const primaryMetadata = { id: 0, dependencies: [], byteLength: 20 };
  const jqMetadata = { id: 1, dependencies: [], byteLength: 10 };
  const yqMetadata = { id: 2, dependencies: [1], byteLength: 30 };
  const groupMetadata = { id: "jq", assetId: 1, dependsOn: [], mask: 1 };
  const slots = [{ table: name, start: 3, count: 2 }];
  const group = { ...groupMetadata, slots };
  const yqGroup = { id: "yq", assetId: 2, dependsOn: ["jq"], mask: 3, slots: [] };
  const assets = {
    primary: { ...primaryMetadata, imports: [], exports: [hint] },
    "m-jq": { ...jqMetadata, imports: [hint], exports: [] },
    "m-yq": { ...yqMetadata, imports: [], exports: [] },
  };
  const installer = { abiRevision: 1, groups: [group, yqGroup] };
  const literal = JSON.stringify({ assets, installer });
  const report = manifestBreakdown(`import "./browser.js";\nconst manifest = ${literal};\nexport { manifest };\n`);
  const size = (value) => expectedByteSizes(JSON.stringify(value));
  const list = (entries) => ({ count: entries.length, ...size(entries) });
  assert.deepEqual(report, {
    ...expectedByteSizes(literal),
    assets: {
      primary: { total: size(assets.primary), imports: list([]), exports: list(assets.primary.exports),
        metadata: { ...size(primaryMetadata), dependenciesCount: 0 } },
      "m-jq": { total: size(assets["m-jq"]), imports: list([hint]), exports: list([]),
        metadata: { ...size(jqMetadata), dependenciesCount: 0 } },
      "m-yq": { total: size(assets["m-yq"]), imports: list([]), exports: list([]),
        metadata: { ...size(yqMetadata), dependenciesCount: 1 } },
    },
    installer: {
      total: size(installer), groupsCount: 2, metadata: size({ abiRevision: 1 }),
      groups: [
        { id: "jq", total: size(group), slots: list(slots),
          metadata: { ...size(groupMetadata), dependsOnCount: 0 } },
        { id: "yq", total: size(yqGroup), slots: list([]),
          metadata: { ...size({ id: "yq", dependsOn: ["jq"], assetId: 2, mask: 3 }), dependsOnCount: 1 } },
      ],
    },
  });
  assert.throws(() => manifestBreakdown("export {};"), /Missing generated browser manifest literal/);
});

test("breaks down graph assets by arm and sorts paths", () => {
  const entries = [
    ["/pilot/z.js", Buffer.from("console.log('é')")],
    ["/control/index.html", Buffer.from("<title>pilot</title>")],
    ["/pilot/assets/primary.wasm", Buffer.from("0061736d01000000", "hex")],
  ];
  const files = new Map(entries.map(([path, bytes]) => [path, compressedAsset(bytes, "application/octet-stream")]));
  const [pilotJs, controlHtml, pilotWasm] = entries.map(([path, bytes]) => ({ path, ...expectedByteSizes(bytes) }));
  const report = assetBreakdown(files);
  assert.deepEqual(Object.keys(report), ["control", "pilot"]);
  assert.deepEqual(report, { control: [controlHtml], pilot: [pilotWasm, pilotJs] });
});

const smokeUrl = "http://127.0.0.1:8000/control/index.html#eager";

function stubPage() {
  return Object.assign(new EventEmitter(), {
    async goto() {
      assert.deepEqual(this.eventNames().sort(), ["console", "pageerror", "requestfailed"]);
    },
    async close() {
      assert.deepEqual(this.eventNames(), []);
      this.closed = true;
    },
  });
}

function diagnosticsFrom(error) {
  const marker = "\nChromium diagnostics: ";
  assert.ok(error.message.includes(marker), error.message);
  return JSON.parse(error.message.split(marker)[1]);
}

test("trip fails fast on the first page error while the result wait is pending", { timeout: 1_000 }, async () => {
  const page = stubPage();
  const pending = Promise.withResolvers();
  page.waitForFunction = () => {
    page.emit("pageerror", new ReferenceError("module initialization failed"));
    page.emit("pageerror", new Error("another page error"));
    return pending.promise;
  };
  await assert.rejects(trip({ newPage: async () => page }, smokeUrl, { log: [] }, 0), (error) => {
    assert.equal(error.name, "ReferenceError");
    assert.match(error.message, /^module initialization failed/);
    assert.deepEqual(diagnosticsFrom(error).pageErrors,
      ["ReferenceError: module initialization failed", "Error: another page error"]);
    return true;
  });
  assert.ok(page.closed);
  pending.reject(new Error("result wait rejected after close"));
  await new Promise((resolve) => setImmediate(resolve));
});

test("trip preserves a timeout and bounds browser diagnostics to the current request window", async () => {
  const page = stubPage();
  const oversized = "x".repeat(700);
  const previous = { path: "/previous", status: 200 };
  const requests = Array.from({ length: 25 }, (_, index) => ({
    path: `/${index}/${oversized}`, status: 404, finishedAt: 1,
  }));
  const timeout = new Error("waitForFunction timed out");
  timeout.name = "TimeoutError";
  page.waitForFunction = async () => {
    page.emit("console", { type: () => "log", text: () => "ignore me" });
    for (let index = 0; index < 25; index++) {
      page.emit("console", { type: () => index % 2 ? "warning" : "error", text: () => oversized });
      page.emit("requestfailed", { url: () => smokeUrl + oversized, failure: () => ({ errorText: oversized }) });
    }
    throw timeout;
  };
  const context = { newPage: async () => page };
  const url = smokeUrl + oversized;
  const server = { log: [previous, ...requests] };
  await assert.rejects(trip(context, url, server, 1), (error) => {
    assert.equal(error.name, "TimeoutError");
    assert.equal(error.cause, timeout);
    const diagnostics = diagnosticsFrom(error);
    assert.deepEqual(diagnostics, {
      url: url.slice(0, 500),
      pageErrors: [],
      consoleMessages: Array.from({ length: 20 }, (_, index) => ({
        type: index % 2 ? "warning" : "error", text: oversized.slice(0, 500),
      })),
      failedRequests: Array.from({ length: 20 }, () => ({ url: url.slice(0, 500), errorText: oversized.slice(0, 500) })),
      requests: requests.slice(-20).map((request) => ({ ...request, path: request.path.slice(0, 500) })),
    });
    return true;
  });
  assert.ok(page.closed);
});

test("trip bounds page errors captured during navigation and skips the result wait", async () => {
  const page = stubPage();
  const goto = page.goto;
  const oversized = "x".repeat(700);
  page.goto = async () => {
    await goto.call(page);
    for (let index = 0; index < 25; index++) page.emit("pageerror", new Error(oversized));
  };
  page.waitForFunction = () => assert.fail("Result wait started after a navigation page error");
  await assert.rejects(trip({ newPage: async () => page }, smokeUrl, { log: [] }, 0), (error) => {
    assert.deepEqual(diagnosticsFrom(error).pageErrors, Array(20).fill(`Error: ${oversized}`.slice(0, 500)));
    return true;
  });
  assert.ok(page.closed);
});

test("trip includes diagnostics on fixture and worker failures and cleans up on success", async () => {
  const result = { commands: {}, worker: { commands: {} } };
  for (const [fixtureResult, message] of [
    [{ error: "fixture error" }, /^fixture error/],
    [{ worker: { error: "worker error" } }, /^Worker failed: worker error/],
    [{}, /^Worker failed: missing result/],
    [result, null],
  ]) {
    const page = stubPage();
    page.waitForFunction = async () => ({ jsonValue: async () => fixtureResult });
    const pending = trip({ newPage: async () => page }, smokeUrl, { log: [] }, 0, { expectWorker: true });
    if (message) {
      await assert.rejects(pending, (error) => {
        assert.match(error.message, message);
        assert.equal(diagnosticsFrom(error).url, smokeUrl);
        return true;
      });
    } else {
      assert.equal(await pending, result);
    }
    assert.ok(page.closed);
  }
});

test("records all paired cohorts and the CLI gate fails closed on partial evidence", async (t) => {
  const root = scratch(t);
  const evidence = newEvidence("a".repeat(40), 7);
  assert.equal(evidence.defaultReleaseUnchanged, false);
  assert.equal(evidence.instrumentationAbsent, false);
  Object.assign(evidence, { browserVersion: "123.0.0.0", instrumentationAbsent: true, defaultReleaseUnchanged: true });
  for (let index = 0; index < 3; index++) {
    const run = {
      cohorts: {}, skippedWorkers: 0, timeouts: 0, nonzeroSubprocesses: 0, validControl: true, oracleMatches: true,
      sizes: {
        control: { gzip: { eagerBytes: 200_000, totalBytes: 300_000 }, brotli: { eagerBytes: 150_000, totalBytes: 220_000 } },
        pilot: { gzip: { eagerBytes: 90_000, totalBytes: 300_000 }, brotli: { eagerBytes: 70_000, totalBytes: 220_000 } },
      },
    };
    const calls = [];
    await collectRun(run, evidence.seed + index, (sample) => {
      calls.push(sample);
      return sample.arm === "control" ? 3 : 4;
    });
    assert.equal(calls.length, 480);
    assert.equal(calls.find(({ cohort }) => cohort === "cold4g").profile, "4g-80ms");
    assert.equal(calls.find(({ cohort }) => cohort === "warmHttpNewRealm").profile, "legacy-20ms");
    for (let i = 0; i < calls.length; i += 2) {
      const { arm, ...first } = calls[i];
      const { arm: other, ...second } = calls[i + 1];
      assert.deepEqual(first, second);
      assert.notEqual(arm, other);
      if (first.index > 0) assert.notEqual(arm, calls[i - 2].arm);
    }
    evidence.runs.push(run);
  }
  const file = join(root, "evidence.json");
  const args = ["--profile", "jq-yq", "--gate", "--evidence", file];
  writeFileSync(file, JSON.stringify(evidence));
  assert.ok(runPilotGate(args).pass);
  evidence.runs[2].cohorts.cold4g.yq.pilot.pop();
  writeFileSync(file, JSON.stringify(evidence));
  const failed = runPilotGate(args);
  assert.equal(failed.pass, false);
  assert.match(failed.failures.join("\n"), /Run 3 cold4g yq pilot must have 30 samples/);
  await assert.rejects(collectRun({ cohorts: {} }, 7, () => NaN), /Invalid timing/);
});
