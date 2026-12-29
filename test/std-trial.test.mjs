import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import { repoRoot } from "../tools/lib.mjs";
import { ABORT_PASSES } from "../tools/strip-panic-relocs.mjs";
import {
  ARMS, analyzeCompileLog, buildArmSpec, evaluateTrial, measureArtifact, postLinkCore, runStdTrial,
} from "../tools/size-trials/std.mjs";
import { scratch } from "./helpers.mjs";

const inherited = {
  LC_ALL: "fr_CA", TZ: "America/Toronto", CARGO_TARGET_DIR: "dist",
  CARGO_ENCODED_RUSTFLAGS: "-C\x1fpanic=unwind", RUSTC_BOOTSTRAP: "other", RUSTFLAGS: "overridden", PATH: "",
};
const baseFlags = [
  "-C link-self-contained=no",
  "-C link-arg=--no-entry",
  "-C link-arg=--skip-wit-component",
  `--remap-path-prefix=${repoRoot}=.`,
  "-C link-arg=--emit-relocs",
];
const cargoArgs = ["+1.96.0", "build", "--release", "--locked", "--offline", "--target", "wasm32-wasip2",
  "-p", "sentropic-bash-kernel"];

test("exact pinned, locked, offline build specifications and isolated environments", () => {
  assert.deepEqual(ARMS, ["plain", "rebuild", "abort"]);
  for (const arm of ARMS) {
    const spec = buildArmSpec(arm, { env: inherited });
    const flags = arm === "abort" ? [...baseFlags, "-Zunstable-options", "-Cpanic=immediate-abort"] : baseFlags;
    const stdArgs = arm === "plain" ? [] : ["-Z", "build-std=core,alloc"];
    const targetDir = join(repoRoot, "tmp", `size-a-${arm}`);
    assert.deepEqual(spec, {
      arm, command: "cargo", args: [...cargoArgs, ...stdArgs, "-vv"], cwd: repoRoot, targetDir, flags,
      artifactPath: join(targetDir, "wasm32-wasip2", "release", "sentropic_bash_kernel.wasm"),
      env: {
        PATH: "", LC_ALL: "C", TZ: "UTC", CARGO_TARGET_DIR: targetDir,
        CARGO_ENCODED_RUSTFLAGS: undefined, RUSTC_BOOTSTRAP: arm === "plain" ? undefined : "1",
        RUSTFLAGS: flags.join(" "),
      },
    });
  }
  assert.equal(inherited.RUSTC_BOOTSTRAP, "other");
  assert.equal(inherited.CARGO_ENCODED_RUSTFLAGS, "-C\x1fpanic=unwind");
});

test("kernel-test passes test-commands on all three arms", () => {
  for (const arm of ARMS) {
    const spec = buildArmSpec(arm, { kernelTest: true, env: {} });
    const stdArgs = arm === "plain" ? [] : ["-Z", "build-std=core,alloc"];
    assert.deepEqual(spec.args, [...cargoArgs, "--features", "test-commands", ...stdArgs, "-vv"]);
  }
});

test("rejects unsafe directories, invalid roots, unknown arms and floating toolchains", () => {
  for (const outDir of ["dist", "tmp/../dist/scratch", "../elsewhere", "tmp", repoRoot, "tmp/refs/a", "tmp/bench-engines/a"]) {
    assert.throws(() => buildArmSpec("plain", { outDir }), /outDir must be/);
  }
  assert.throws(() => buildArmSpec("plain", { root: "" }), /root must be/);
  assert.throws(() => buildArmSpec("plain", { root: join(repoRoot, "BRANCH.md") }), /root must be/);
  assert.throws(() => buildArmSpec("other"), /unknown standard library arm/);
  for (const toolchain of ["nightly", "nightly-x86_64-unknown-linux-gnu", "stable", "1.96"]) {
    assert.throws(() => buildArmSpec("plain", { toolchain }), /toolchain must be pinned/);
  }
  const outDir = join(repoRoot, "tmp/custom-arm");
  const spec = buildArmSpec("plain", { root: repoRoot, outDir, toolchain: "nightly-2026-12-28" });
  assert.equal(spec.targetDir, outDir);
  assert.equal(spec.args[0], "+nightly-2026-12-28");
});

test("rejects a target directory that escapes through a real symlink", t => {
  const dir = scratch("std-trial-symlink");
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = join(dir, "repo");
  mkdirSync(join(root, "tmp"), { recursive: true });
  symlinkSync(dir, join(root, "tmp", "escape"), "dir");
  assert.throws(() => buildArmSpec("plain", { root, outDir: "tmp/escape/target" }), /invalid outDir component/);
});

const rustc = (crate, flags) =>
  `     Running \`CARGO_CRATE_NAME=${crate} "/pinned/bin/rustc" --crate-name ${crate} --target wasm32-wasip2 ${flags}\``;
const hostBuildScript = "     Running `CARGO_CRATE_NAME=build_script_build " +
  "/pinned/bin/rustc --crate-name build_script_build --edition=2021 kernel/build.rs " +
  "--crate-type bin --emit=dep-info,link -C embed-bitcode=no -C debug-assertions=off`";
const plainLog = rustc("sentropic_bash_kernel", "-C panic=abort -C opt-level=z");
const rebuildLog = [
  rustc("core", '-C "opt-level=z" -Cpanic=abort'),
  rustc("alloc", "-C opt-level='z' --codegen=panic=abort"),
].join("\n");
const abortLog = rebuildLog.replaceAll("panic=abort", "panic=immediate-abort");

test("checks per-invocation panic strategies and matches both std crates at size level z", () => {
  assert.deepEqual(analyzeCompileLog(plainLog, "plain"), { ok: true, reasons: [] });
  assert.deepEqual(analyzeCompileLog(rebuildLog, "rebuild"), { ok: true, reasons: [] });
  assert.deepEqual(analyzeCompileLog(abortLog, "abort"), { ok: true, reasons: [] });
  const diagnostic = "warning: possible values include -C panic=abort and -C panic=unwind";
  assert.equal(analyzeCompileLog(`${diagnostic}\n${abortLog}`, "abort").ok, true);
});

test("ignores host build scripts alongside target builds and requires a target invocation", () => {
  assert.deepEqual(analyzeCompileLog(`${hostBuildScript}\n${abortLog}`, "abort"), { ok: true, reasons: [] });
  assert.deepEqual(analyzeCompileLog(hostBuildScript, "plain"), {
    ok: false, reasons: ["no verbose rustc invocations"],
  });
});

test("abort accepts Cargo's release profile panic flag followed by the RUSTFLAGS override", () => {
  const log = rebuildLog.split("\n").map(line => line.replace(/`$/, " -Cpanic=immediate-abort`")).join("\n");
  assert.deepEqual(analyzeCompileLog(log, "abort"), { ok: true, reasons: [] });
});

test("plain and rebuild reject duplicate panic strategies whether conflicting or identical", () => {
  for (const [arm, log] of [["plain", plainLog], ["rebuild", rebuildLog]]) {
    for (const flags of [
      "-C panic=abort -Cpanic=immediate-abort",
      "-C panic=unwind -Cpanic=immediate-abort",
      "-C panic=abort --codegen=panic=abort",
    ]) {
      const report = analyzeCompileLog(`${log}\n${rustc("kernel", flags)}`, arm);
      assert.equal(report.ok, false);
      assert.match(report.reasons[0], /duplicate panic strategy in kernel/);
    }
  }
});

test("abort requires immediate-abort on each rustc invocation", () => {
  for (const flags of ["", "-Cpanic=abort", "-C panic=unwind", "--codegen=panic=unknown"]) {
    const report = analyzeCompileLog(`${abortLog}\n${rustc("kernel", flags)}`, "abort");
    assert.equal(report.ok, false, flags);
    assert.match(report.reasons[0], /kernel: expected panic=immediate-abort/);
  }
});

test("abort rejects a reversed override and reports the effective panic strategy", () => {
  const flags = "-Cpanic=immediate-abort -Cpanic=abort";
  const report = analyzeCompileLog(`${abortLog}\n${rustc("kernel", flags)}`, "abort");
  assert.equal(report.ok, false);
  assert.match(report.reasons[0], /duplicate panic strategy in kernel/);
  assert.match(report.reasons[1], /kernel: expected panic=immediate-abort, found panic=abort/);
});

test("abort rejects overrides from unwind, repeated abort flags and three panic flags", () => {
  for (const flags of [
    "-Cpanic=unwind -Cpanic=immediate-abort",
    "-Cpanic=abort -Cpanic=abort",
    "-Cpanic=abort -Cpanic=abort -Cpanic=immediate-abort",
  ]) {
    const report = analyzeCompileLog(`${abortLog}\n${rustc("kernel", flags)}`, "abort");
    assert.equal(report.ok, false, flags);
    assert.match(report.reasons[0], /duplicate panic strategy in kernel/);
  }
});

test("plain and rebuild reject immediate-abort, including mixed rebuild logs", () => {
  const mixedLog = rebuildLog.replace("--codegen=panic=abort", "--codegen=panic=immediate-abort");
  for (const [arm, log, crate] of [
    ["plain", plainLog.replace("panic=abort", "panic=immediate-abort"), "sentropic_bash_kernel"],
    ["rebuild", abortLog, "alloc"],
    ["rebuild", mixedLog, "alloc"],
  ]) {
    const report = analyzeCompileLog(log, arm);
    assert.equal(report.ok, false, arm);
    assert.ok(report.reasons.includes(`${crate}: unexpected panic=immediate-abort for ${arm}`));
  }
});

test("rejects missing rustc commands or missing, overridden and non-z std builds", () => {
  assert.deepEqual(analyzeCompileLog("Fresh core\nFresh alloc", "rebuild").reasons, [
    "no verbose rustc invocations", "core was not compiled with opt-level=z", "alloc was not compiled with opt-level=z",
  ]);
  assert.deepEqual(analyzeCompileLog(rustc("alloc", "-Copt-level=z -Cpanic=immediate-abort"), "abort").reasons, [
    "core was not compiled with opt-level=z",
  ]);
  assert.deepEqual(analyzeCompileLog(`${rebuildLog}\n${rustc("alloc", "-C opt-level=z -Copt-level=3")}`, "rebuild").reasons, [
    "alloc was not compiled with opt-level=z",
  ]);
});

const bytes = size => {
  let value = 12345;
  return Buffer.from(Array.from({ length: size }, () => {
    value = Math.imul(value, 1664525) + 1013904223 | 0;
    return value >>> 24;
  }));
};

test("measures exact byte counts, SHA-256, gzip level 9 and Brotli quality 11", () => {
  for (const data of [Buffer.alloc(0), Buffer.from("abc"), Buffer.concat([bytes(4096), Buffer.alloc(2048, 255)])]) {
    assert.deepEqual(measureArtifact(data), {
      raw: data.length,
      sha256: createHash("sha256").update(data).digest("hex"),
      gzip: gzipSync(data, { level: 9 }).length,
      br: brotliCompressSync(data, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
    });
  }
  assert.throws(() => measureArtifact("abc"), /artifact must be a byte view/);
});

const coreHeader = Buffer.from("0061736d01000000", "hex");
const customSection = (name, payload) => [0, 1 + name.length + payload.length, name.length, ...Buffer.from(name), ...payload];

test("post-link runs the relocation proof, ordered optimizer passes and pinned validation feature set", () => {
  const sections = Buffer.from([10, 1, 0, 11, 1, 0]); // Empty code and data sections.
  const optimized = Buffer.concat([coreHeader, sections]);
  const linked = Buffer.concat([optimized, Buffer.from([
    ...customSection("linking", [2, 8, 1, 0]), // Version 2 with an empty symbol table.
    ...customSection("reloc.CODE", [0, 0]),
    ...customSection("reloc.DATA", [1, 0]),
  ])]);
  const { components } = JSON.parse(readFileSync(join(repoRoot, "tools/components.json"), "utf8"));
  const { args, features } = components["kernel-test"].wasmOpt;
  const calls = [];
  const result = postLinkCore(linked, {
    kernelTest: true,
    optimize(stubbed, flags) {
      calls.push("optimize");
      assert.deepEqual(stubbed, optimized);
      assert.deepEqual(flags, [...ABORT_PASSES, ...args]);
      return optimized;
    },
    validate(wasm, allowedFeatures) {
      calls.push("validate");
      assert.deepEqual(wasm, optimized);
      assert.equal(allowedFeatures, features);
      assert.equal(WebAssembly.validate(wasm), true);
    },
  });
  assert.deepEqual(calls, ["optimize", "validate"]);
  assert.deepEqual(result.bytes, optimized);
  assert.equal(result.relocationProof.status, "ok");
  assert.throws(() => postLinkCore(optimized, {
    optimize: () => assert.fail("unproven input reached the optimizer"),
    validate: () => assert.fail("unproven input reached validation"),
  }), /no linking section; link with --emit-relocs/);
  assert.throws(() => postLinkCore(linked, {
    optimize: () => optimized,
    validate: () => { throw new Error("validation failed"); },
  }), /validation failed/);
});

const ok = { status: "ok" };
const row = (gzip, br = 7000, sha256 = "a".repeat(64)) => ({ gzip, br, sha256, relocationProof: ok });
const rows = (rebuild = row(14_000), abort = row(13_500)) => ({ plain: row(20_000), rebuild, abort });

test("stops below the gzip-9 threshold or on a Brotli-11 regression", () => {
  assert.deepEqual(evaluateTrial(rows(row(15_001), row(15_002))), {
    winner: "stop",
    reasons: ["rebuild: gzip-9 saving 4999 B is below 5000 B", "abort: gzip-9 saving 4998 B is below 5000 B"],
  });
  assert.deepEqual(evaluateTrial(rows(row(15_000, 7001), row(14_000, 7002))), {
    winner: "stop",
    reasons: ["rebuild: Brotli-11 regression (+1 B)", "abort: Brotli-11 regression (+2 B)"],
  });
});

test("requires every arm and aborts the trial on failed or missing relocation proof", () => {
  const { plain, rebuild } = rows();
  assert.deepEqual(evaluateTrial({ plain, rebuild }), { winner: "stop", reasons: ["abort: missing arm result"] });
  const results = rows();
  results.abort.relocationProof = { status: "failed", reason: "missing reloc.CODE" };
  assert.deepEqual(evaluateTrial(results), { winner: "stop", reasons: ["abort: relocation proof failed (missing reloc.CODE)"] });
  delete results.abort.relocationProof;
  assert.match(evaluateTrial(results).reasons[0], /abort: relocation proof failed/);
});

test("requires reproducible measurements and proven post-link output for all repeats", () => {
  const results = rows();
  results.plain.repeat = row(20_000);
  assert.deepEqual(evaluateTrial(results).reasons, ["rebuild: missing repeat result", "abort: missing repeat result"]);
  results.rebuild.repeat = row(14_000);
  results.abort.repeat = row(13_500, 7000, "b".repeat(64));
  assert.deepEqual(evaluateTrial(results), { winner: "stop", reasons: ["abort: nondeterministic SHA-256"] });
  results.abort.repeat = row(13_500);
  assert.equal(evaluateTrial(results).winner, "rebuild");
  results.rebuild.repeat.relocationProof = { status: "failed" };
  assert.match(evaluateTrial(results).reasons[0], /rebuild repeat: relocation proof failed/);
});

test("disqualifies reported trap, poison, stack and limit regressions", () => {
  for (const runtimeFlag of ["trap", "poison", "stack", "limit"]) {
    const result = evaluateTrial(rows(
      { ...row(14_000), regressions: { [runtimeFlag]: true } },
      row(15_001),
    ));
    assert.equal(result.winner, "stop");
    assert.equal(result.reasons[0], `rebuild: ${runtimeFlag} regression`);
  }
  const results = rows({ ...row(14_000), regressions: { trap: true } });
  assert.equal(evaluateTrial(results).winner, "abort");
  results.plain.regressions = { poison: true };
  assert.deepEqual(evaluateTrial(results), { winner: "stop", reasons: ["plain: poison regression"] });
});

test("selects a qualifying arm at the threshold and applies the abort margin", () => {
  for (const [rebuild, abort, winner] of [
    [15_000, 15_001, "rebuild"],
    [15_001, 15_000, "abort"],
    [14_000, 13_001, "rebuild"],
    [14_000, 13_000, "abort"],
    [14_000, 12_999, "abort"],
    [14_000, 14_000, "rebuild"],
    [13_000, 13_999, "rebuild"],
  ]) {
    assert.deepEqual(evaluateTrial(rows(row(rebuild), row(abort))), { winner, reasons: [] });
  }
  assert.equal(evaluateTrial(rows(), { abortMarginBytes: 400 }).winner, "abort");
  assert.equal(evaluateTrial(rows(), { minSavingBytes: 6501 }).winner, "stop");
  assert.throws(() => evaluateTrial(rows(), { minSavingBytes: -1 }), /nonnegative integer/);
  assert.throws(() => evaluateTrial(rows(), { abortMarginBytes: NaN }), /nonnegative integer/);
});

test("orchestrates the three arms through post-link with a separate target and hash for each repeat", async () => {
  const calls = [];
  const payloads = { plain: bytes(20_000), rebuild: bytes(13_000), abort: bytes(12_500) };
  const result = await runStdTrial({
    env: {}, repeat: true, kernelTest: true,
    async exec(command, args, spec) {
      calls.push(["exec", spec]);
      assert.equal(command, "cargo");
      assert.deepEqual(args.slice(0, 11), [...cargoArgs, "--features", "test-commands"]);
      assert.equal(spec.cwd, repoRoot);
      assert.equal(spec.env.CARGO_TARGET_DIR, spec.targetDir);
      // Cargo emits its verbose invocations on stderr.
      return { status: 0, stderr: { plain: plainLog, rebuild: rebuildLog, abort: abortLog }[spec.arm] };
    },
    async postLink(spec) {
      calls.push(["postLink", spec]);
      assert.equal(spec.artifactPath, join(spec.targetDir, "wasm32-wasip2/release/sentropic_bash_kernel.wasm"));
      return { bytes: payloads[spec.arm], relocationProof: ok };
    },
  });
  assert.equal(result.winner, "rebuild");
  assert.deepEqual(calls.map(([phase]) => phase), Array.from({ length: 6 }, () => ["exec", "postLink"]).flat());
  assert.deepEqual(calls.filter(([phase]) => phase === "exec").map(([, spec]) => spec.targetDir),
    ARMS.flatMap(arm => [join(repoRoot, "tmp", `size-a-${arm}`), join(repoRoot, "tmp", `size-a-${arm}`, "repeat")]));
  for (const arm of ARMS) {
    const { repeat, ...first } = result.results[arm];
    assert.deepEqual(first, repeat);
    assert.equal(first.sha256, measureArtifact(payloads[arm]).sha256);
  }
});

test("stops orchestration on failed builds, bad compile logs, failed proofs and changed hashes", async () => {
  const neverPostLink = () => assert.fail("failed build reached post-link");
  let result = await runStdTrial({
    exec: () => ({ status: 101, stderr: "offline cache miss" }), postLink: neverPostLink,
  });
  assert.deepEqual(result.reasons, ["plain: Cargo build failed (status 101)\noffline cache miss"]);

  result = await runStdTrial({
    exec: () => ({ status: 0, stderr: rustc("kernel", "-Cpanic=abort -Cpanic=unwind") }),
    postLink: neverPostLink,
  });
  assert.match(result.reasons[0], /plain: duplicate panic strategy/);

  const exec = () => ({ status: 0, stdout: plainLog });
  result = await runStdTrial({
    exec,
    postLink: () => ({ relocationProof: { status: "failed", reason: "missing relocation" } }),
  });
  assert.deepEqual(result.reasons, ["plain: relocation proof failed (missing relocation)"]);

  result = await runStdTrial({
    exec, repeat: true,
    postLink: ({ targetDir }) => ({ bytes: Buffer.from(targetDir), relocationProof: ok }),
  });
  assert.equal(result.winner, "stop");
  assert.deepEqual(result.reasons, ["plain: nondeterministic SHA-256"]);
  assert.deepEqual(Object.keys(result.results), ["plain"]);
});

function node(args, env = {}) {
  const run = spawnSync(process.execPath, args, {
    cwd: repoRoot, env: { ...process.env, NODE_TEST_CONTEXT: undefined, PATH: "", ...env }, encoding: "utf8",
  });
  assert.ifError(run.error);
  assert.equal(run.status, 0, run.stderr || run.stdout);
  return run.stdout;
}

test("CLI plans are deterministic and CLI fixture and evaluation run with no tools on PATH", () => {
  const cli = "tools/size-trials/std.mjs";
  const plan = node([cli, "--plan"], inherited);
  assert.equal(node([cli, "--plan"], { CARGO_ENCODED_RUSTFLAGS: "override", TZ: "GMT" }), plan);
  assert.deepEqual(JSON.parse(plan), JSON.parse(JSON.stringify(ARMS.map(arm => buildArmSpec(arm, { env: {} })))));
  assert.equal(node([cli, "--fixture"]), "std trial fixture passed\n");
  assert.deepEqual(JSON.parse(node([cli, "--evaluate", "tools/components.json"])), {
    winner: "stop",
    reasons: ARMS.map(arm => `${arm}: missing arm result`),
  });
});

test("lazy CI std-fixture mode executes the Node test suite", {
  skip: process.env.STD_TRIAL_TEST_INNER === "1" && "already inside the CI subprocess",
}, () => {
  const output = node(["tools/lazy/ci.mjs", "--mode=std-fixture"], { STD_TRIAL_TEST_INNER: "1" });
  assert.match(output, /ok \d+ - exact pinned, locked, offline build specifications/);
  assert.match(output, /^# fail 0$/m);
});
