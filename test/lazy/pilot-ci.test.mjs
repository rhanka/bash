import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { gunzipSync, brotliCompressSync } from "node:zlib";
import { repoRoot, sha256 } from "../../tools/lib.mjs";
import { assertReleaseSnapshot, releaseSnapshot } from "../../tools/lazy/ci.mjs";
import { decodeWasm } from "../../tools/lazy/decode.mjs";
import { computeClosures } from "../../tools/lazy/graph.mjs";
import { loadGroups } from "../../tools/lazy/groups.mjs";
import { ROOT_MONOLITH } from "../../tools/lazy/pack.mjs";
import { assembleSplitPack, assertUninstrumented, guardedLaunches } from "../../tools/lazy/pilot-build.mjs";
import { collectRun, compressedAsset, graphSizes, newEvidence } from "../../tools/lazy/pilot-ci.mjs";
import { runPilotGate } from "../../tools/lazy/pilot.mjs";
import { validateSplitPack } from "../../tools/lazy/validate-pack.mjs";

function scratch(t) {
  const parent = join(repoRoot, "tmp");
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(join(parent, "pilot-ci-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return root;
}

test("builds a content-bound browser manifest and validates the staged pack", (t) => {
  const root = scratch(t);
  const wasm = Buffer.from("0061736d01000000", "hex");
  const audit = ["primary", "m-jq", "m-yq"].map((name, index) => ({
    name, byteLength: wasm.length, sha256: sha256(wasm),
    imports: index ? [{ module: "primary", name: "table", kind: "table" }] : [],
    exports: [], patchRanges: index ? [{ table: 0, start: index, count: 1 }] : [],
  }));
  const config = loadGroups();
  const files = [ROOT_MONOLITH, "dist/js/browser-split.js", "package.json"];
  const { manifest, plan, entrySource } = assembleSplitPack(config, audit, files);
  const { assets, installer } = manifest;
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
  const result = computeClosures(wasm, { config, names, verifiedLaunches, guardedRegistry: true });
  assert.deepEqual(result.groups.map(({ labels }) => labels), [["f1"], ["f2"]]);
  assert.deepEqual(computeClosures(wasm, { config, names, verifiedLaunches }).guarded, []);
  assert.throws(() => guardedLaunches(decodeWasm(wasm), { ...names, 2: "other" }, config), /one guarded yq start/);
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
