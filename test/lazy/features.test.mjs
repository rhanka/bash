import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { join } from "node:path";
import test from "node:test";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import { components, repoRoot, sha256 } from "../../tools/lib.mjs";
import { ABORT_PASSES } from "../../tools/strip-panic-relocs.mjs";
import {
  ARMS, ENGINE_FLOORS, auditOpcodes, buildArmSpec, evaluateFeatureTrial, measureArtifact,
  postLinkCore, probeFeatures, runFeatureTrial,
} from "../../tools/size-trials/features.mjs";

const expectedFeatures = {
  none: [], "tail-call": ["tail-call"], "extended-const": ["extended-const"], both: ["tail-call", "extended-const"],
};

test("all four plans preserve the probe and propagate release flags to both kernels", () => {
  assert.deepEqual(ARMS, Object.keys(expectedFeatures));
  const base = components();
  const buildSource = fs.readFileSync(join(repoRoot, "tools/build.mjs"), "utf8");
  const baseFlags = [
    "-C link-self-contained=no", "-C link-arg=--no-entry", "-C link-arg=--skip-wit-component",
    `--remap-path-prefix=${repoRoot}=.`, "-C link-arg=--emit-relocs",
  ];
  let position = buildSource.indexOf("function buildCore(");
  for (const flag of baseFlags) {
    const next = buildSource.indexOf(flag.replace(repoRoot, "${repoRoot}"), position);
    assert.ok(next > position, flag);
    position = next;
  }

  const dirs = new Set();
  for (const [arm, features] of Object.entries(expectedFeatures)) {
    const plan = buildArmSpec(arm, { env: { CARGO_ENCODED_RUSTFLAGS: "ignored" } });
    assert.equal(plan.arm, arm);
    assert.equal(plan.toolchain, "1.96.0");
    assert.deepEqual(plan.features, features);
    assert.deepEqual(plan.components.probe, base.probe);
    const targetFlag = features.length ? [`-C target-feature=${features.map(feature => `+${feature}`).join(",")}`] : [];
    for (const name of ["kernel", "kernel-test"]) {
      const spec = plan.components[name];
      const original = base[name];
      assert.equal(spec.env.RUSTFLAGS, [...baseFlags, ...targetFlag].join(" "));
      assert.equal(spec.env.CARGO_ENCODED_RUSTFLAGS, undefined);
      assert.equal(spec.cwd, repoRoot);
      assert.equal(spec.env.CARGO_TARGET_DIR, join(plan.outDir, name, "target"));
      assert.equal(spec.artifactPath, join(spec.env.CARGO_TARGET_DIR, "wasm32-wasip2/release/sentropic_bash_kernel.wasm"));
      assert.equal(spec.command, "cargo");
      assert.deepEqual(spec.args, [
        "+1.96.0", "build", "--release", "--locked", "--offline", "--target", "wasm32-wasip2", "-p",
        "sentropic-bash-kernel", ...(name === "kernel-test" ? ["--features", "test-commands"] : []),
      ]);
      const enables = features.map(feature => `--enable-${feature}`);
      assert.deepEqual(spec.wasmOpt.args, ["--mvp-features", ...enables, ...original.wasmOpt.args.slice(1)]);
      for (const flag of enables) {
        const offset = spec.wasmOpt.args.indexOf(flag);
        assert.ok(offset > spec.wasmOpt.args.indexOf("--mvp-features"));
        for (const pass of ["--dealign", "--no-inline=*", "-Oz"]) {
          assert.ok(offset < spec.wasmOpt.args.indexOf(pass));
        }
      }
      assert.equal(spec.wasmOpt.features, [original.wasmOpt.features, ...features].join(","));
      assert.deepEqual(spec.features, original.features);
      dirs.add(spec.env.CARGO_TARGET_DIR);
    }
  }
  assert.equal(dirs.size, 8);
});

test("plans reject unsafe outDirs, unknown arms and floating toolchains", () => {
  for (const outDir of ["dist", "dist/test", ".", "tmp", "../escape", "tmp/../../escape", "tmp/a/../b", join(repoRoot, "../escape")]) {
    assert.throws(() => buildArmSpec("none", { outDir }), /outDir must/);
  }
  assert.throws(() => buildArmSpec("none", { outDir: "tmp/refs/example" }), /shared scratch/);
  assert.throws(() => buildArmSpec("none", { outDir: "tmp/bench-engines/example" }), /shared scratch/);
  assert.throws(() => buildArmSpec("toString"), /unknown feature arm/);
  for (const toolchain of ["stable", "beta", "nightly", "1.96", "+1.96.0", "1.96.0\n"]) {
    assert.throws(() => buildArmSpec("none", { toolchain }), /must be a pinned release/);
  }
  const outDir = join(repoRoot, "tmp/size-c1-custom");
  assert.equal(buildArmSpec("none", { outDir, toolchain: "nightly-2026-06-01" }).outDir, outDir);
});

test("build plans pin locale and timezone for both kernels", () => {
  for (const arm of ARMS) {
    const plan = buildArmSpec(arm, { env: { LC_ALL: "fr_CA", TZ: "America/Toronto" } });
    for (const name of ["kernel", "kernel-test"]) {
      assert.equal(plan.components[name].env.LC_ALL, "C");
      assert.equal(plan.components[name].env.TZ, "UTC");
    }
  }
});

test("plans reject a symlink at tmp, in an arm path or in a component target", t => {
  const original = fs.lstatSync;
  const symlink = { isDirectory: () => false, isSymbolicLink: () => true };
  const stage = join(repoRoot, "tmp/size-c1-mocked");
  const directories = [stage, join(stage, "kernel"), join(stage, "kernel/target")];
  let symlinkAt;
  const mock = t.mock.method(fs, "lstatSync", (path, options) => {
    if (path === symlinkAt) return symlink;
    if (directories.includes(path)) return { isDirectory: () => true };
    return original(path, options);
  });
  syncBuiltinESMExports();
  try {
    for (symlinkAt of [join(repoRoot, "tmp"), ...directories]) {
      assert.throws(() => buildArmSpec("none", { outDir: stage }), /must be a real directory/);
    }
  } finally {
    mock.mock.restore();
    syncBuiltinESMExports();
  }
});

test("engine floors and representative probes agree with the expected Node probe results", () => {
  assert.deepEqual(ENGINE_FLOORS, {
    "tail-call": { chrome: "112", firefox: "121", safari: "18.2", node: "20.0" },
    "extended-const": { chrome: "114", firefox: "112", safari: "17.4", node: "21.0" },
    both: { chrome: "114", firefox: "121", safari: "18.2", node: "22.12" },
  });
  assert.deepEqual(probeFeatures(), { "tail-call": true, "extended-const": true, both: true, invalid: false });
});

function u32(value) {
  const bytes = [];
  do {
    const next = value & 0x7f;
    value >>>= 7;
    bytes.push(next | (value ? 0x80 : 0));
  } while (value);
  return bytes;
}

const section = (id, payload) => [id, ...u32(payload.length), ...payload];
const custom = (name, payload) => section(0, [...u32(name.length), ...Buffer.from(name), ...payload]);
const moduleOf = (...sections) => Buffer.from([0, 97, 115, 109, 1, 0, 0, 0, ...sections.flat()]);
const types = section(1, [1, 0x60, 0, 0]);
const funcs = section(3, [1, 0]);
const table = section(4, [1, 0x70, 0, 1]);
const memory = section(5, [1, 0, 1]);
const extendedI32 = [0x41, 1, 0x41, 2, 0x6a, 0x0b];
const global = section(6, [1, 0x7f, 0, ...extendedI32]);
const code = instructions => section(10, [1, ...u32(instructions.length + 2), 0, ...instructions, 0x0b]);
const emptyData = section(11, [0]);
const zeroOpcodes = () => ({ returnCall: 0, returnCallIndirect: 0, extendedConst: { global: 0, data: 0, elem: 0 } });

test("opcode audit decodes tail calls and ignores identical bytes in immediates and payloads", () => {
  const body = [0x02, 0x40, 0x41, 0x12, 0x1a, 0x41, 0x13, 0x1a, 0x12, 0, 0x0b, 0x41, 0, 0x13, 0, 0];
  assert.deepEqual(auditOpcodes(moduleOf(types, funcs, table, code(body))), {
    ...zeroOpcodes(), returnCall: 1, returnCallIndirect: 1,
  });
  const baseline = moduleOf(
    types, funcs, memory, section(6, [1, 0x7f, 0, 0x41, 0x6b, 0x0b]),
    code([0x43, 0x12, 0x13, 0x6a, 0x0b, 0x1a]),
    section(11, [1, 0, 0x41, 0, 0x0b, 3, 0x12, 0x13, 0x6a]),
    custom("fixture", [0x12, 0x13, 0x6a]),
  );
  assert.deepEqual(auditOpcodes(baseline), zeroOpcodes());
});

test("opcode audit counts extended expressions across globals, data and elements", () => {
  const element = section(9, [2, 0, ...extendedI32, 0, 4, ...extendedI32, 1, 0xd0, 0x70, 0x0b]);
  const data = section(11, [3, 0, ...extendedI32, 0, 1, 2, 0x12, 0x13, 2, 0, ...extendedI32, 0]);
  const globals = section(6, [2, 0x7f, 0, ...extendedI32, 0x7e, 0, 0x42, 7, 0x42, 3, 0x7d, 0x0b]);
  assert.deepEqual(auditOpcodes(moduleOf(table, memory, globals, element, data)), {
    ...zeroOpcodes(), extendedConst: { global: 2, data: 2, elem: 2 },
  });
});

test("opcode audit refuses malformed sections, invalid instructions and invalid LEBs", () => {
  assert.throws(() => auditOpcodes(moduleOf([10, 128, 128, 128, 128, 16])), /invalid wasm u32/);
  assert.throws(() => auditOpcodes(moduleOf([10, 8, 0])), /overruns end/);
  assert.throws(() => auditOpcodes(moduleOf(types, funcs, code([0xff]))), /invalid Wasm/);
  assert.throws(() => auditOpcodes(moduleOf(types, funcs, code([0x12, 128, 128, 128, 128, 16]))), /invalid Wasm/);
});

test("opcode audit refuses a valid SIMD instruction outside the supported features", () => {
  const v128Const = [0xfd, 0x0c, ...Buffer.alloc(16)];
  const wasm = moduleOf(types, funcs, code([...v128Const, 0x1a])); // Drop the vector.
  assert.equal(WebAssembly.validate(wasm), true);
  assert.throws(() => auditOpcodes(wasm), /unsupported Wasm opcode 0xfd/);
});

test("measureArtifact uses raw bytes, SHA-256, gzip-9 and Brotli-11", () => {
  const bytes = Buffer.from("not the full buffer: feature fixture").subarray(21);
  assert.deepEqual(measureArtifact(bytes), {
    raw: bytes.length, sha256: sha256(bytes), gzip: gzipSync(bytes, { level: 9 }).length,
    br: brotliCompressSync(bytes, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
  });
});

function resultsFixture() {
  return Object.fromEntries(ARMS.map((arm, index) => {
    const opcodes = zeroOpcodes();
    if (expectedFeatures[arm].includes("tail-call")) opcodes.returnCallIndirect = 1;
    if (expectedFeatures[arm].includes("extended-const")) opcodes.extendedConst.global = 1;
    return [arm, {
      raw: 20000, gzip: index ? 6000 : 10000, br: 5000, sha256: String(index).repeat(64),
      relocationProof: { status: "ok" }, opcodes, stackStress: true, toolValidation: true,
      perf: { M1: 0.02, M4: 0.02 }, engineSupportUnchanged: true,
    }];
  }));
}

function loneCandidate() {
  const results = resultsFixture();
  results["extended-const"].gzip = results.both.gzip = results.none.gzip;
  return results;
}

test("evaluation disqualifies single-feature arms with opcodes from the other feature", () => {
  for (const [arm, feature, contaminate] of [
    ["tail-call", "extended-const", opcodes => { opcodes.extendedConst.global = 5; }],
    ["extended-const", "tail-call", opcodes => { opcodes.returnCall = 7; }],
  ]) {
    const results = resultsFixture();
    for (const other of ARMS.slice(1)) {
      if (other !== arm) results[other].gzip = results.none.gzip;
    }
    contaminate(results[arm].opcodes);
    const trial = evaluateFeatureTrial(results);
    assert.equal(trial.winner, "stop");
    assert.equal(trial.audit[arm].status, "disqualified");
    assert.deepEqual(trial.audit[arm].reasons, [`${arm}: unexpected ${feature} opcodes`]);
  }
});

test("evaluation stops when the baseline contains tail-call or extended-const opcodes", () => {
  for (const [feature, contaminate] of [
    ["tail-call", opcodes => { opcodes.returnCall = 9; }],
    ["extended-const", opcodes => { opcodes.extendedConst.global = 3; }],
  ]) {
    const results = resultsFixture();
    contaminate(results.none.opcodes);
    const trial = evaluateFeatureTrial(results);
    assert.equal(trial.winner, "stop");
    assert.equal(trial.audit.none.status, "disqualified");
    assert.ok(trial.reasons.includes(`none: unexpected ${feature} opcodes`));
  }
});

test("evaluation also checks opcode evidence on baseline repeats", () => {
  const results = resultsFixture();
  for (const arm of ARMS) results[arm].repeat = structuredClone(results[arm]);
  results.none.repeat.opcodes.returnCallIndirect = 1;
  const trial = evaluateFeatureTrial(results);
  assert.equal(trial.winner, "stop");
  assert.ok(trial.reasons.includes("none repeat: unexpected tail-call opcodes"));
});

for (const [label, modify, reason] of [
  ["gzip saving below 3000 B", r => { r.gzip = 7001; }, "gzip-9 saving 2999 B is below 3000 B"],
  ["Brotli regression", r => { r.br++; }, "Brotli-11 regression (+1 B)"],
  ["excessive M1", r => { r.perf.M1 = 0.020001; }, "paired M1 regression 0.020001 exceeds 0.02"],
  ["excessive M4", r => { r.perf.M4 = 0.020001; }, "paired M4 regression 0.020001 exceeds 0.02"],
  ["missing M1", r => { delete r.perf.M1; }, "missing or invalid paired M1 regression"],
  ["missing M4", r => { delete r.perf.M4; }, "missing or invalid paired M4 regression"],
  ["nonfinite perf", r => { r.perf.M4 = Infinity; }, "missing or invalid paired M4 regression"],
  ["stack stress failure", r => { r.stackStress = false; }, "stack stress failed"],
  ["missing stack stress", r => { delete r.stackStress; }, "missing or invalid stack stress flag"],
  ["tool validation failure", r => { r.toolValidation = false; }, "tool validation failed"],
  ["missing tool validation", r => { delete r.toolValidation; }, "missing or invalid tool validation flag"],
  ["no relevant opcodes", r => { r.opcodes = zeroOpcodes(); }, "no emitted tail-call opcodes"],
  ["negative opcode count", r => { r.opcodes.returnCall = -1; }, "missing or invalid tail-call opcode counts"],
  ["invalid raw count", r => { r.raw = Number.MAX_SAFE_INTEGER + 1; }, "missing or invalid raw, gzip-9 or Brotli-11 byte counts"],
  ["invalid gzip count", r => { r.gzip = -1; }, "missing or invalid raw, gzip-9 or Brotli-11 byte counts"],
  ["invalid Brotli count", r => { r.br = 1.5; }, "missing or invalid raw, gzip-9 or Brotli-11 byte counts"],
  ["invalid hash", r => { r.sha256 = "A".repeat(64); }, "missing or invalid SHA-256"],
  ["failed relocation proof", r => { r.relocationProof = { status: "failed", reason: "missing reloc.CODE" }; }, "relocation proof failed (missing reloc.CODE)"],
  ["missing compatibility evidence", r => { delete r.engineSupportUnchanged; }, "unchanged engine support or owner acceptance of a raised floor is required"],
]) {
  test(`evaluation stops for ${label}`, () => {
    const results = loneCandidate();
    modify(results["tail-call"]);
    const trial = evaluateFeatureTrial(results);
    assert.equal(trial.winner, "stop");
    assert.equal(trial.audit["tail-call"].status, "disqualified");
    assert.ok(trial.reasons.includes(`tail-call: ${reason}`), JSON.stringify(trial.reasons));
  });
}

test("evidence for all four arms is required, including reproducible repeat hashes and byte counts", () => {
  const results = resultsFixture();
  for (const arm of ARMS) results[arm].repeat = structuredClone(results[arm]);
  assert.equal(evaluateFeatureTrial(results).winner, "tail-call");
  results.both.repeat.sha256 = "f".repeat(64);
  assert.ok(evaluateFeatureTrial(results).reasons.includes("both: nondeterministic SHA-256 across repeats"));
  results.both.repeat.sha256 = results.both.sha256;
  results.both.repeat.raw++;
  assert.ok(evaluateFeatureTrial(results).reasons.includes("both: byte counts differ across repeats"));
  delete results.both.repeat;
  assert.ok(evaluateFeatureTrial(results).reasons.includes("both repeat: missing result"));
  delete results.both;
  const incomplete = evaluateFeatureTrial(results);
  assert.equal(incomplete.winner, "stop");
  assert.ok(incomplete.reasons.includes("both: missing result"));
  assert.equal(incomplete.audit["tail-call"].status, "blocked");
  assert.equal(evaluateFeatureTrial({ ...resultsFixture(), surprise: {} }).winner, "stop");
});

test("reported test failures and performance regressions still stop an arm with optional evidence", () => {
  const results = loneCandidate();
  const tail = results["tail-call"];
  delete tail.perf;
  delete tail.stackStress;
  delete tail.toolValidation;
  tail.engineSupportUnchanged = false;
  const opts = { requirePerf: false, requireStackStress: false, requireToolValidation: false, acceptRaisedFloor: true };
  assert.equal(evaluateFeatureTrial(results, opts).winner, "tail-call");
  tail.perf = { M4: 0.03 };
  tail.toolValidation = false;
  tail.stackStress = false;
  const trial = evaluateFeatureTrial(results, opts);
  assert.equal(trial.winner, "stop");
  assert.deepEqual(trial.audit["tail-call"].reasons, [
    "tail-call: stack stress failed", "tail-call: tool validation failed", "tail-call: paired M4 regression 0.03 exceeds 0.02",
  ]);
});

test("selection favors smaller subsets, then gzip saving, then stable arm order", () => {
  const results = resultsFixture();
  results.both.gzip = 2000;
  assert.equal(evaluateFeatureTrial(results).winner, "tail-call");
  results["extended-const"].gzip = 5999;
  const bySaving = evaluateFeatureTrial(results);
  assert.equal(bySaving.winner, "extended-const");
  assert.deepEqual(bySaving.audit.both.reasons, ["both: extended-const ranked first by smaller feature subset"]);
  assert.deepEqual(bySaving.audit["tail-call"].reasons, ["tail-call: extended-const ranked first by larger gzip-9 saving"]);
  results["tail-call"].gzip = 5999;
  assert.deepEqual(evaluateFeatureTrial(results).audit["extended-const"].reasons,
    ["extended-const: tail-call ranked first by stable arm order"]);
  results["tail-call"].gzip = 7000;
  results["extended-const"].gzip = 7001;
  assert.equal(evaluateFeatureTrial(results).winner, "tail-call");
});

test("both needs emitted operations for both features and the audit records every losing arm", () => {
  const results = loneCandidate();
  results.both.gzip = 7000;
  results.both.opcodes.returnCallIndirect = 0;
  const trial = evaluateFeatureTrial(results);
  assert.equal(trial.winner, "tail-call");
  assert.equal(trial.audit.none.status, "baseline");
  assert.equal(trial.audit["tail-call"].status, "winner");
  assert.deepEqual(trial.audit["extended-const"].reasons, ["extended-const: gzip-9 saving 0 B is below 3000 B"]);
  assert.deepEqual(trial.audit.both.reasons, ["both: no emitted tail-call opcodes"]);
  results.both.opcodes.returnCall = 1;
  results["tail-call"].stackStress = false;
  assert.equal(evaluateFeatureTrial(results).winner, "both");
  results.none.toolValidation = false;
  assert.equal(evaluateFeatureTrial(results).winner, "stop");
});

function linkedFixture(arm, padding = []) {
  const tail = expectedFeatures[arm].includes("tail-call");
  const extended = expectedFeatures[arm].includes("extended-const");
  const body = [
    types, funcs, ...(tail ? [table] : []), ...(extended ? [global] : []),
    code(tail ? [0x41, 0, 0x13, 0, 0] : []), emptyData,
  ];
  if (padding.length) body.push(custom("component-type:fixture", padding));
  const codeIndex = body.findIndex(([id]) => id === 10);
  return {
    optimized: moduleOf(...body),
    linked: moduleOf(...body,
      custom("linking", [2, 8, 1, 0]),
      custom("reloc.CODE", [codeIndex, 0]),
      custom("reloc.DATA", [codeIndex + 1, 0])),
  };
}

test("post-link rejects unproved input and uses tool validation on proved bytes", () => {
  const { linked, optimized } = linkedFixture("both");
  const wasmOpt = buildArmSpec("both").components.kernel.wasmOpt;
  let optimizedCalls = 0;
  const optimize = () => { optimizedCalls++; return optimized; };
  assert.throws(() => postLinkCore(optimized, wasmOpt, { optimize, validate: () => true }), /no linking section/);
  assert.equal(optimizedCalls, 0);
  assert.throws(() => postLinkCore(linked, wasmOpt, { optimize, validate: () => false }), /tool validation failed/);
  assert.equal(optimizedCalls, 1);
});

test("runner builds and proves both kernels per arm and repeat through injected hooks", async () => {
  let seed = 42;
  const padding = Array.from({ length: 7000 }, () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed >>> 24;
  });
  const execs = [];
  const validations = [];
  const trial = await runFeatureTrial({
    env: {},
    repeat: true,
    async exec(command, args, spec) {
      assert.equal(command, "cargo");
      assert.equal(args[0], "+1.96.0");
      execs.push(spec.env.CARGO_TARGET_DIR);
      return { status: 0 };
    },
    async postLink(spec) {
      const { linked, optimized } = linkedFixture(spec.arm, spec.arm === "none" ? padding : []);
      return {
        bytes: linked,
        optimize(stubbed, args) {
          assert.ok(WebAssembly.validate(stubbed));
          assert.deepEqual(args, [...ABORT_PASSES, ...spec.wasmOpt.args]);
          return optimized;
        },
        validate(bytes, features) {
          assert.deepEqual(bytes, optimized);
          assert.equal(features, spec.wasmOpt.features);
          validations.push([spec.arm, spec.component]);
          return WebAssembly.validate(bytes);
        },
      };
    },
    async check({ kernel, kernelTest }, { arm, run }) {
      assert.ok(WebAssembly.validate(kernel));
      assert.deepEqual(kernelTest, kernel);
      assert.ok(ARMS.includes(arm));
      assert.ok(run === 1 || run === 2);
      return { stackStress: true, perf: { M1: 0.01, M4: 0.02 }, engineSupportUnchanged: true };
    },
  });
  assert.equal(trial.winner, "tail-call", JSON.stringify(trial.reasons));
  assert.equal(execs.length, 16);
  assert.equal(new Set(execs).size, 16);
  assert.deepEqual(validations, ARMS.flatMap(arm => [1, 2].flatMap(() => [[arm, "kernel"], [arm, "kernel-test"]])));
  for (const arm of ARMS) {
    const result = trial.results[arm];
    assert.equal(result.relocationProof.status, "ok");
    assert.equal(result.toolValidation, true);
    assert.deepEqual(result.opcodes, result.beforeOpcodes);
    assert.deepEqual(result.opcodes, result.kernelTestOpcodes);
    assert.equal(result.sha256, result.repeat.sha256);
    assert.equal(result.kernelTestSha256, result.repeat.kernelTestSha256);
  }
});

test("runner requires hooks and reports failed builds and kernel-test proofs", async () => {
  await assert.rejects(runFeatureTrial(), /requires injected exec and postLink/);
  const result = await runFeatureTrial({
    env: {},
    exec: (_command, _args, spec) => ({ status: spec.arm === "both" ? 2 : 0, stderr: "fixture failure" }),
    postLink(spec) {
      const { linked, optimized } = linkedFixture(spec.arm);
      return {
        bytes: spec.component === "kernel-test" && spec.arm === "tail-call" ? optimized : linked,
        optimize: () => optimized,
        validate: () => true,
      };
    },
  });
  assert.equal(result.winner, "stop");
  assert.ok(result.reasons.some(reason => /tail-call: kernel-test: .*no linking section/.test(reason)));
  assert.ok(result.reasons.includes("both: kernel: build failed (status 2) fixture failure"));
});

test("feature trial CLI runs plan, probe, fixture and evaluate with an empty PATH", () => {
  const cli = join(repoRoot, "tools/size-trials/features.mjs");
  function run(args, input) {
    const result = spawnSync(process.execPath, [cli, ...args], { encoding: "utf8", env: { PATH: "" }, input });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, "");
    return result.stdout;
  }

  assert.deepEqual(JSON.parse(run(["--plan"])).map(({ arm, toolchain }) => [arm, toolchain]),
    ARMS.map(arm => [arm, "1.96.0"]));
  assert.deepEqual(JSON.parse(run(["--probe"])), probeFeatures());
  assert.equal(run(["--fixture"]), "feature trial fixture passed\n");
  assert.equal(JSON.parse(run(["--evaluate", "-"], JSON.stringify(resultsFixture()))).winner, "tail-call");
});
