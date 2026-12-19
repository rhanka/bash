#!/usr/bin/env node
// SZ-BC2 §4.2 speed bench (SZ §8.3). CI only: ours at the PR,
// ours at the base and pinned just-bash 3.6.0 run interleaved in one job.
// The runner and every judge module (speed-gate, workloads, fetch-engines) and
// pins.json come from the base commit (--base-root); the PR tree (--pr-root) is
// only data: the package under test. There is no fallback to PR judges, except
// the declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no bench/).
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { readJson, repoRoot, sha256File, walk } from "../tools/lib.mjs";
import * as localGate from "./speed-gate.mjs";
import * as localWork from "./workloads.mjs";
import * as localFetch from "./fetch-engines.mjs";

/** Parsed CLI. --base-root is required: without the base tree nothing is judgeable,
 * and judging the PR with PR modules would let a PR weaken its own gate. Strict:
 * unknown tokens fail, a flag never takes a flag as its value, and a repeated
 * flag keeps its LAST value (so BENCH_ARGS overrides the Makefile). */
export function parseBenchArgs(argv) {
  const valued = new Set(["--base-root", "--pr-root", "--out"]);
  const boolean = new Set(["--allow-g0-bootstrap"]);
  const vals = {};
  let bootstrap = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) throw new Error(`bench: unexpected token ${a} (allowed flags: ${[...valued, ...boolean].join(", ")})`);
    if (boolean.has(a)) { bootstrap = true; continue; }
    if (!valued.has(a)) throw new Error(`bench: unknown argument ${a} (allowed: ${[...valued, ...boolean].join(", ")})`);
    const v = argv[i + 1];
    if (v === undefined || v === "" || v.startsWith("--")) throw new Error(`bench: ${a} requires a value, got ${v ?? "nothing"}`);
    vals[a] = v;
    i++;
  }
  const base = vals["--base-root"], pr = vals["--pr-root"], out = vals["--out"];
  if (!base) throw new Error("bench: missing --base-root (base worktree); refusing to judge the PR with PR judges (SZ §8.1)");
  // The PR tree defaults to the workspace the runner was started in (Makefile
  // and CI both pass --pr-root .), never to the judge's own repoRoot: a base
  // copy of this runner lives under ${BENCH_BASE_ROOT}/bench/, so repoRoot would
  // benchmark base against base.
  const prRoot = pr ? resolve(pr) : resolve(process.cwd());
  return { baseRoot: resolve(base), prRoot, outDir: resolve(out ?? join(prRoot, "tmp", "bench-results")), bootstrap };
}

const JUDGE_FILES = ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "pins.json", "b1.mjs", "b2.mjs", "m4.mjs"];

/** Base-commit judges (SZ §8.1). Throws when the base root or any judge module is
 * missing, or when a judge fails to import: a PR must never fall back to judging
 * itself. The declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no
 * bench/ yet) is the only exception, and it is impossible once the base has bench/.
 * Bootstrap is refused whenever ANY base judge file exists (not only when all do),
 * and the refusal names that file. */
export async function loadJudges(baseRoot, { bootstrap = false } = {}) {
  if (!existsSync(baseRoot)) throw new Error(`bench: base root ${baseRoot} is missing; no fallback to PR judges (SZ §8.1)`);
  const present = JUDGE_FILES.filter((f) => existsSync(join(baseRoot, "bench", f)));
  if (bootstrap && present.length) {
    throw new Error(`bench: --allow-g0-bootstrap refused: base ${baseRoot} already has bench/${present[0]} (bootstrap is one-time; run base judges) (SZ §8.1)`);
  }
  if (present.length < JUDGE_FILES.length && !bootstrap) {
    const missing = JUDGE_FILES.filter((f) => !present.includes(f));
    throw new Error(`bench: base judges missing (${missing.join(", ")}); declare the one-time G-0 bootstrap or run base judges (SZ §8.1)`);
  }
  if (present.length < JUDGE_FILES.length) {
    const pin = JSON.parse(readFileSync(join(repoRoot, "bench", "pins.json"), "utf8")).reference;
    return { b2: await import("./b2.mjs"), gate: localGate, work: localWork, fetch: localFetch, pin, bootstrap: true,
      from: `G-0 bootstrap (--allow-g0-bootstrap): base ${baseRoot} has no bench/ yet; PR judges as the declared one-time exception` };
  }
  try {
    const [gate, work, fetch, b2] = await Promise.all(
      ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "b2.mjs"].map((f) => import(pathToFileURL(join(baseRoot, "bench", f)).href)));
    const pin = JSON.parse(readFileSync(join(baseRoot, "bench", "pins.json"), "utf8")).reference;
    return { gate, work, fetch, b2, pin, bootstrap: false, from: `base judges ${baseRoot}` };
  } catch (e) {
    throw new Error(`bench: base judge import failed: ${e.message}; no fallback to PR judges (SZ §8.1)`);
  }
}

/** G-0 baseline proposal: the measured M1c values this run publishes so the owner
 * can freeze RECORDED.M1c (OD14). Until frozen, M1c validity stays pending. */
export function g0BaselineProposal(pass) {
  const m = pass.M1c ?? {};
  return { M1c: { ref: m.ref ?? null, ours: m.ours ?? null, base: m.base ?? null },
    note: "G-0 proposal: freeze workloads RECORDED.M1c to the reference value (OD14)" };
}

/** SZ-A9 snapshot comparison (OD12), info only: no return value here ever reaches
 * the gate, the verdict or the exit code. Two shapes are possible and the caller
 * treats them identically:
 *  - `info`: the plain variant was built and the A9 rows were measured;
 *  - `error` / `unavailable`: the comparison could not run (`oracle`, `timing`,
 *    no build), reported in results.json and in the summary, never gating.
 * The report carries no verdict field on purpose: the keep/drop call belongs to
 * OD12, so a run of this block cannot pass or fail the job. */
export function snapshotReport(outcome) {
  const note = "info only: the A9 rows never change the verdict; OD12 drops the snapshot whenever M1 stays under its cap without it";
  if (!outcome || outcome.kind === "unavailable") {
    return { unavailable: true, note: `${outcome?.reason ?? "no snapshot-less build"}; gating metrics unaffected` };
  }
  if (outcome.kind === "error") {
    return { error: String(outcome.error ?? "unknown error").slice(0, 200), stage: outcome.stage ?? null,
      note: "snapshot-less measurement failed; reported only, gating metrics unaffected" };
  }
  const m1 = outcome.M1 ?? {}, m1c = outcome.M1c ?? {};
  return {
    plainOut: outcome.plainOut, snapshotOut: outcome.snapshotOut,
    M1: { plain: m1.plain ?? null, snapshot: m1.snapshot ?? null, ref: m1.ref ?? null,
      deltaMs: typeof m1.plain === "number" && typeof m1.snapshot === "number" ? m1.plain - m1.snapshot : null,
      cap: outcome.cap ?? null },
    M1c: { plain: m1c.plain ?? null, snapshot: m1c.snapshot ?? null, ref: m1c.ref ?? null },
    note,
  };
}

/** Whether the info-only A9 rows measured anything usable. A failure is reported
 * to the caller and never thrown: `runSnapshotComparison` catches its own stages. */
export function snapshotMeasured(snapshot) {
  return typeof snapshot?.M1?.plain === "number";
}

/** M2x (deferred instantiation), info only: no return value here reaches the gate, the verdict or the
 * exit code. `new Bash()` no longer instantiates the kernel, so the cost the owner must see is the pair
 * "construction + first exec", measured for ours (and the base when it is staged) and for the reference.
 * The shape mirrors `snapshotReport`: `info` with per-label medians, or `error`/`unavailable` with the
 * reason, and never a verdict field. */
export function m2xReport(outcome) {
  const note = "info only: M2x never changes the verdict; it shows the cost the deferral moves from M2 to the first exec, against the base and the reference";
  if (!outcome || outcome.kind === "unavailable") {
    return { unavailable: true, note: `${outcome?.reason ?? "no engine staged"}; gating metrics unaffected` };
  }
  if (outcome.kind === "error") {
    return { error: String(outcome.error ?? "unknown error").slice(0, 200), stage: outcome.stage ?? null,
      note: "M2x measurement failed; reported only, gating metrics unaffected" };
  }
  const m = outcome.medians ?? {};
  return { ours: m.ours ?? null, base: m.base ?? null, ref: m.ref ?? null,
    n: outcome.n ?? null, counts: outcome.counts ?? null, note };
}

/** Whether the info-only M2x row measured anything usable. */
export function m2xMeasured(m2x) {
  return typeof m2x?.ours === "number";
}

/** M2x rows, info only: one process per engine and per round, each building a fresh shell and timing the
 * first `exec` after 20 discarded iterations. The rounds interleave the ORDER between engines only, like
 * `measureWarm`, so the engines share thermal conditions; each engine still runs its own loop. Steps are
 * isolated so a failure is reported and never fails the job. */
export async function runM2xComparison({ oursUrl, baseUrl, refUrl, work, gate, prRoot, deps = {} } = {}) {
  const runFn = deps.run ?? run;
  const distFn = deps.dist ?? dist;
  const labels = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]].filter(([, u]) => u);
  if (labels.length === 0) return { kind: "unavailable", reason: "no engine staged" };
  const names = labels.map(([n]) => n);
  const samples = Object.fromEntries(names.map((n) => [n, []]));
  try {
    for (let r = 0; r < names.length; r++) {
      const order = names.slice(r).concat(names.slice(0, r));
      for (const name of order) {
        const url = labels.find(([n]) => n === name)[1];
        // A loop, not a spread: one process returns thousands of samples, past the argument limit.
        for (const x of JSON.parse(runFn(work.m2xWarmProgram(url), ["--expose-gc"], prRoot))) samples[name].push(x);
      }
    }
    const medians = Object.fromEntries(names.map((n) => [n, distFn(samples[n], gate).median]));
    const counts = Object.fromEntries(names.map((n) => [n, samples[n].length]));
    return { kind: "info", medians, n: samples.ours.length, counts };
  } catch (e) {
    return { kind: "error", stage: "timing", error: e.message };
  }
}

/** SZ-A9 rows, info only: the M1/M1c workloads re-measured on the plain kernel
 * (`SZ_NO_SNAPSHOT=1`, artefacts under `tmp/no-snapshot/`) next to the snapshot
 * kernel and the reference, through the same oracle programs and the same runner
 * methods the gating metrics use. Every stage is isolated so a failure in the A9
 * block is reported and never fails the job.
 *  - build: reuse tmp/no-snapshot/ when present, else one toolchain build;
 *  - oracle: the plain entry must pass the M1 oracle before anything is timed;
 *  - timing: measureCold and measureWarm at main's methods (per-engine loops, no
 *    round-robin over samples), the same ones the gating metrics use.
 * `deps` injects the runner primitives so the block is testable without a build. */
export async function runSnapshotComparison({ prRoot, oursUrl, refUrl, work, gate, plainUrl, deps = {} } = {}) {
  // The build stage is total: `buildPlain` already swallows its own errors, and a
  // throwing injected builder lands on `unavailable` rather than on the caller.
  let snapshotUrl = plainUrl;
  let buildError = null;
  try { if (deps.buildPlain) snapshotUrl = deps.buildPlain(prRoot); } catch (e) { snapshotUrl = null; buildError = String(e?.message ?? e).slice(-300); }
  if (!snapshotUrl) return { kind: "unavailable", reason: buildError ? `no snapshot-less build: ${buildError}` : "no snapshot-less build" };
  const oracleRun = deps.run ?? run;
  try {
    oracleRun(`const { Bash } = await import(${snapshotUrl}); const r = await new Bash().exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error("plain oracle mismatch");`, [], prRoot);
  } catch (e) {
    return { kind: "error", stage: "oracle", error: e.message };
  }
  const measureWarmFn = deps.measureWarm ?? measureWarm;
  // M1 reuses measureCold, whose only side effect is a `run` spawn per sample: the
  // injected `run` is what makes the same loop hermetic in a test.
  const measureColdFn = deps.measureCold ?? ((ls) => measureCold(ls, work, gate, prRoot, oracleRun));
  const distFn = deps.dist ?? dist;
  const plainOut = work.SNAPSHOT?.plainOut ?? "tmp/no-snapshot";
  const snapshotOut = work.SNAPSHOT?.snapshotOut ?? "dist";
  try {
    const labels = [["plain", snapshotUrl], ["snapshot", oursUrl], ["ref", refUrl]].filter(([, u]) => u);
    // Cold first (M1), then the warm M1c loop: both are the M1/M1c methods the
    // gating metrics use, so the A9 rows are comparable to the table above.
    const cold = measureColdFn(labels, work, gate, prRoot);
    const m1cSamples = measureWarmFn(labels, work, gate, prRoot, { kind: "M1c", seed: 41 });
    const by = Object.fromEntries(Object.entries(cold).map(([k, v]) => [k, distFn(v, gate)]));
    const m1c = Object.fromEntries(Object.entries(m1cSamples).map(([k, v]) => [k, distFn(v, gate)]));
    return {
      kind: "info", plainOut, snapshotOut, cap: work.METRICS?.M1?.absolute ?? null,
      M1: { plain: by.plain?.median ?? null, snapshot: by.snapshot?.median ?? null, ref: by.ref?.median ?? null },
      M1c: { plain: m1c.plain?.median ?? null, snapshot: m1c.snapshot?.median ?? null, ref: m1c.ref?.median ?? null },
    };
  } catch (e) {
    return { kind: "error", stage: "timing", error: e.message, plainOut, snapshotOut };
  }
}

/** Entry containment: the resolved package entry must stay strictly inside
 * installedRoot, judged on real paths only. There is no lexical fallback: an
 * entry that does not exist, or a dangling symlink, throws instead of matching
 * a prefix; a `.` entry resolving to the root itself throws (an entry is a file,
 * not the package), as does any directory an extensionless specifier could
 * resolve to (a directory import is not a module entry, and reading it throws
 * EISDIR). A PR setting exports["."] or main to a ../ or absolute path, or
 * symlinking out of the packed tree, must not benchmark unpacked PR files. */
export function assertEntryInside(installedRoot, entry, { exists = existsSync, realpath = realpathSync, stat = statSync } = {}) {
  const abs = resolve(installedRoot, entry);
  let realRoot, realEntry;
  try { realRoot = realpath(installedRoot); } catch { throw new Error(`bench: installed root ${installedRoot} does not exist`); }
  try { realEntry = realpath(abs); } catch { throw new Error(`bench: package entry ${entry} does not resolve (missing file or dangling symlink)`); }
  if (realEntry === realRoot) throw new Error(`bench: package entry ${entry} resolves to the installed root ${installedRoot}, not a file`);
  if (!realEntry.startsWith(realRoot + "/")) throw new Error(`bench: package entry ${entry} escapes installed root ${installedRoot}`);
  if (!exists(realEntry)) throw new Error(`bench: package entry ${entry} does not exist`);
  if (!stat(realEntry)?.isFile()) throw new Error(`bench: package entry ${entry} is not a regular file`);
  return realEntry;
}

const childEnv = (workspace = repoRoot) => ({ ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: join(workspace, "tmp", "bench-tmp") });
const run = (src, flags = [], workspace = repoRoot) => execFileSync(process.execPath, [...flags, "--input-type=module", "--eval", src],
  { cwd: workspace, env: childEnv(workspace), encoding: "utf8", maxBuffer: 64 << 20, timeout: 45_000, killSignal: "SIGKILL" });
export { run as runChild };

// 3 seeds x 30 shuffled interleaved rounds per attempt (Annex H). Sample
// arrays are preallocated (90 slots per label) so the timed loop never resizes.
// `exec` defaults to the module `run`: the SZ-A9 block passes an injected spawn so
// its comparison is exercisable without a build, the gating call is unchanged.
function measureCold(labels, work, gate, workspace, exec = run) {
  const total = 90;
  const samples = Object.fromEntries(labels.map(([n]) => [n, new Array(total)]));
  const counters = Object.fromEntries(labels.map(([n]) => [n, 0]));
  for (const seed of [1, 2, 3]) {
    let s = seed;
    const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);
    for (let r = 0; r < 30; r++) {
      const order = labels.slice();
      for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }
      for (const [name, url] of order) samples[name][counters[name]++] = JSON.parse(exec(work.coldProgram(url), [], workspace)).tCold;
    }
  }
  return samples;
}

// Warm sampling at the 038a6ab method (see workloads.engineProgram): each engine
// runs its own sample loop in its own process, per metric, because that is the
// method RECORDED was measured with (SZ §8.3 validity, 0.6x-1.25x). Rounds only
// interleave the ORDER between engines (ours, base, ref per round) so they share
// thermal/turbo conditions; a round-robin over per-sample engines was PR #89's
// method change and voided every run. `seed` reorders the retry.
/** Appends a child's JSON sample array to `target` one by one (no spread, whatever the count). */
export function appendSamples(target, json) {
  for (const x of JSON.parse(json)) target.push(x);
  return target;
}

export function measureWarm(labels, work, gate, workspace, { kind, seed = 1, exec = run } = {}) {
  const names = labels.map(([n]) => n);
  const samples = Object.fromEntries(names.map((n) => [n, []]));
  let s = seed >>> 0;
  const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);
  for (let r = 0; r < names.length; r++) {
    const order = names.slice();
    for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }
    // A loop, not a spread: a cheap operation (a deferred `new Bash()`) fills its time budget with
    // hundreds of thousands of samples, past the argument limit of a spread call.
    for (const name of order) {
      appendSamples(samples[name], exec(work.engineProgram(kind, labels.find(([n]) => n === name)[1]), ["--expose-gc"], workspace));
    }
  }
  return samples;
}

const dist = (xs, gate) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });

/** One engine's round batch, as its child printed it: exactly PERF_SAMPLES finite, positive
 * measurements for every workload of the table, and no id the table does not define. Pooling a
 * short batch would judge three samples instead of fifteen, and a null or negative one would poison
 * the median, so a batch that is not whole is rejected here and the gate fails closed. */
export function assertRoundSamples(payload, work, name, round) {
  const ids = work.PERF_WORKLOADS.map((w) => w.id);
  const unknown = Object.keys(payload ?? {}).filter((id) => !ids.includes(id));
  if (unknown.length) throw new Error(`incomplete measurement: ${name} round ${round + 1} returned unknown workload ${unknown[0]}`);
  for (const id of ids) {
    const xs = payload?.[id];
    if (!Array.isArray(xs) || xs.length !== work.PERF_SAMPLES) {
      throw new Error(`incomplete measurement: ${name} round ${round + 1} ${id}: ${Array.isArray(xs) ? xs.length : "no"} sample(s), expected ${work.PERF_SAMPLES}`);
    }
    for (const x of xs) {
      if (!Number.isFinite(x) || x <= 0) throw new Error(`incomplete measurement: ${name} round ${round + 1} ${id}: ${JSON.stringify(x)} is not a finite positive duration`);
    }
  }
  return payload;
}

/** Per-workload construct gate (owner decision 12/12: the CI timing gate compares @sentropic/bash
 * with the pinned just-bash on the same runner, never with an absolute latency or a JavaScript
 * calibration). PERF_ROUNDS interleaved rounds; every round runs one process per engine over all
 * workloads, in a rotated order, so each engine keeps its own loop while the two share the
 * machine's conditions round by round. The median over the pooled samples is each engine's value
 * and the ratio to just-bash is judged against the workload ceiling (bench/workloads.mjs).
 * Fails closed: a missing engine, a child that throws (which includes any oracle mismatch), a round
 * batch that is not exactly PERF_SAMPLES finite positive samples per workload (assertRoundSamples) or
 * a workload without two medians fails the gate instead of passing it. */
export function runWorkloadComparison({ oursUrl, refUrl, work, gate, prRoot, deps = {} } = {}) {
  const runFn = deps.run ?? run;
  if (!oursUrl || !refUrl) return { verdict: "fail", rows: [], error: "no engine staged" };
  const labels = [["ours", oursUrl], ["ref", refUrl]];
  const samples = Object.fromEntries(labels.map(([n]) => [n, {}]));
  try {
    for (let round = 0; round < work.PERF_ROUNDS; round++) {
      const order = round % 2 === 1 ? [labels[1], labels[0]] : labels;
      for (const [name, url] of order) {
        // A loop, not a spread: the sample arrays are per workload.
        const batch = assertRoundSamples(JSON.parse(runFn(work.perfProgram(url), [], prRoot)), work, name, round);
        for (const [id, xs] of Object.entries(batch)) {
          for (const x of xs) (samples[name][id] ??= []).push(x);
        }
      }
    }
  } catch (e) {
    return { verdict: "fail", rows: [], error: String(e?.message ?? e).slice(-300) };
  }
  const medians = Object.fromEntries(labels.map(([n]) => [n,
    Object.fromEntries(work.PERF_WORKLOADS.map((w) => [w.id, gate.median(samples[n][w.id] ?? [])]))]));
  const decided = gate.decideWorkloads(work.PERF_WORKLOADS.map((w) => ({ id: w.id, ours: medians.ours[w.id],
    ref: medians.ref[w.id], ceiling: w.ceiling })));
  const g = work.PERF_GROWTH;
  const growth = { ...g, ...gate.decideGrowth({ small: medians.ours[g.small], large: medians.ours[g.large], cap: g.cap }) };
  const verdict = decided.verdict === "pass" && growth.verdict === "pass" ? "pass" : "fail";
  return { verdict, rows: decided.rows, failures: decided.failures, growth,
    counts: Object.fromEntries(labels.map(([n]) => [n,
      Object.fromEntries(work.PERF_WORKLOADS.map((w) => [w.id, samples[n][w.id]?.length ?? 0]))])) };
}

/** SZ-A9: the plain kernel entry (`SZ_NO_SNAPSHOT=1`, artefacts under
 * tmp/no-snapshot/), built once and reused across attempts. When the variant cannot
 * be produced it throws; the A9 block then reports `unavailable` with the reason,
 * and the gating run is untouched. */
function buildPlain(workspace = repoRoot) {
  // Throws with the build's stderr tail so the report says why the variant is missing;
  // runSnapshotComparison turns any throw into an "unavailable" row.
  const entry = join(workspace, "tmp", "no-snapshot", "js", "index.js");
  if (!existsSync(entry)) {
    try {
      execFileSync(process.execPath, [join(workspace, "tools", "build.mjs")],
        { cwd: workspace, env: { ...childEnv(workspace), SZ_NO_SNAPSHOT: "1" }, stdio: ["ignore", "ignore", "pipe"], maxBuffer: 64 << 20 });
    } catch (e) {
      throw new Error(`build failed: ${String(e.stderr ?? e.message).trim().slice(-300)}`);
    }
  }
  if (!existsSync(entry)) throw new Error(`build produced no ${entry}`);
  return JSON.stringify(pathToFileURL(entry).href);
}

// Test the packed default engine outside timed children. An echo-compatible
// stub must actually drive the kernel's Fiber. No hooks enter the reference.
export async function probeEngine(Bash, role) {
  let runs = 0;
  const bash = role === "ref" ? new Bash() : new Bash({
    [Symbol.for("@sentropic/bash.internal")]: {
      onEngine({ Fiber }) {
        const run = Fiber.prototype.run;
        Fiber.prototype.run = function (...args) {
          runs++;
          return run.apply(this, args);
        };
      },
    },
  });
  const result = await bash.exec("echo hi");
  if (result?.stdout !== "hi\n" || result.stderr !== "" || result.exitCode !== 0) throw new Error(role + " oracle mismatch");
  if (role !== "ref" && !runs) throw new Error(role + " wrong engine: no kernel Fiber.run");
}

/** sha256 over every shipped file under dist/js (the JS host files and
 * kernel/kernel.core.wasm), path-qualified, so two trees whose shipped artifacts
 * are byte-identical compare equal. This is the rule-(a) identity check of the
 * noise-robust breach-row gate: same bytes ⇒ any base-vs-PR timing delta is
 * runner noise, never a regression. */
export function shippedArtifactDigest(root) {
  const dir = join(root, "dist", "js");
  const h = createHash("sha256");
  for (const p of walk(dir)) {
    h.update(relative(dir, p).split(sep).join("/"));
    h.update("\0");
    h.update(readFileSync(p));
  }
  return h.digest("hex");
}

// Bind each role to its own installation and compare both packaged loaders
// with the corresponding release. Identical base and PR hashes are legal.
export function verifyEngines(labels, { engines, baseRoot, prRoot, pin }, exec = run) {
  const records = {};
  for (const role of ["ours", "base", "ref"]) {
    const url = labels.find(([name]) => name === role)?.[1];
    if (!url) throw new Error("missing engine " + role);
    const name = role === "ref" ? "just-bash" : "@sentropic/bash";
    const root = join(engines, role, "consumer", "node_modules", name);
    const pkg = readJson(join(root, "package.json"));
    if (pkg.name !== name || (role === "ref" && (pkg.version !== "3.6.0" || pin.name !== name || pin.version !== pkg.version))) {
      throw new Error("wrong engine for " + role);
    }
    const entry = assertEntryInside(root, fileURLToPath(JSON.parse(url)));
    records[role] = { name, version: pkg.version };
    if (role !== "ref") {
      const source = role === "ours" ? prRoot : baseRoot;
      const core = "dist/js/kernel/kernel.core.wasm";
      const sha = sha256File(assertEntryInside(root, core));
      if (sha !== sha256File(join(source, core))) throw new Error(role + " wrong engine: packed core differs from release");
      records[role].coreSha256 = sha;
      records[role].shippedSha256 = shippedArtifactDigest(source);
    }
    exec(`const { Bash } = await import(${JSON.stringify(pathToFileURL(entry))}); await (${probeEngine})(Bash, "${role}");`, [], prRoot);
  }
  return records;
}

// Keep the G-0 methods and reseed only the rows voided by runner validity.
// `noise.identical` says the shipped artifacts (wasm + JS host) are
// byte-identical between base and PR, so a breach-row timing delta is noise
// (rule (a)); every row also carries the relative spread of its own samples so
// the judge can derive the spread-based noise margin (rule (b)).
export function measureRequired(labels, { work, gate, b2, noise = {} }, prRoot, exec = run) {
  const identical = noise.identical === true;
  const relSpread = gate.relSpread ?? localGate.relSpread;
  const rowMs = {};
  const warmSeeds = { M2: 11, M3a: 21, M1c: 31 };
  const result = b2.runAttempts((attempt, ids) => {
    const rows = { M2_fam2: { ours: null }, M1b: { ours: null }, M1d: { ours: null } };
    let rssSeeds;
    for (const id of ids) {
      const start = performance.now();
      if (id === "M1" || Object.hasOwn(warmSeeds, id)) {
        const samples = id === "M1" ? measureCold(labels, work, gate, prRoot, exec)
          : measureWarm(labels, work, gate, prRoot, { kind: id, seed: warmSeeds[id] + attempt, exec });
        rows[id] = { ours: gate.median(samples.ours), ref: gate.median(samples.ref),
          base: gate.median(samples.base), baseP95: gate.p95(samples.base),
          oursSpread: relSpread(samples.ours), baseSpread: relSpread(samples.base), identical };
      } else {
        const measured = b2.measureAdditionalRow(labels, id, exec, prRoot);
        rows[id] = { ...measured.row, identical };
        rssSeeds = measured.rssSeeds ?? rssSeeds;
      }
      rowMs[id] = (rowMs[id] ?? 0) + performance.now() - start;
    }
    return { rows, rssSeeds };
  });
  return { ...result, rowMs };
}

async function main(argv = process.argv.slice(2)) {
  localFetch.assertCI();
  const { baseRoot, prRoot, outDir, bootstrap } = parseBenchArgs(argv);
  mkdirSync(outDir, { recursive: true });
  mkdirSync(join(prRoot, "tmp", "bench-tmp"), { recursive: true });
  const { gate, work, fetch, b2, pin, from } = await loadJudges(baseRoot, { bootstrap });
  const ownerNotices = [];
  // Engines live under the workspace (PR tree), not the base worktree, so base
  // staging cannot pollute the PR tree and browser-metrics finds `ours` at
  // workspace tmp/bench-engines. The consumer template comes from the base
  // judges (fetch root = baseRoot).
  const engines = join(prRoot, "tmp", "bench-engines");
  const refRoot = fetch.installReference(pin, join(engines, "ref"), baseRoot);
  const refPkg = JSON.parse(readFileSync(join(refRoot, "package.json"), "utf8"));
  const refEntry = fetch.resolveNodeEntry(refPkg);
  if (!refEntry) throw new Error("reference package.json names no node entry");
  const refUrl = JSON.stringify(pathToFileURL(assertEntryInside(refRoot, refEntry)).href);
  // Package entry resolved through `exports` on the PACKED installed package
  // (resolveNodeEntry), not a hardcoded dist/js/index.js, so the timed entry
  // cannot diverge from what the tarball ships and package.json files entries
  // cannot widen the graph. Entry containment is enforced: the resolved entry
  // must stay strictly inside the staged package root (realpath check).
  const stage = (src, tag) => {
    const installedRoot = fetch.installOurs(src, join(engines, tag), prRoot);
    const pkg = JSON.parse(readFileSync(join(installedRoot, "package.json"), "utf8"));
    const entry = fetch.resolveNodeEntry(pkg);
    if (!entry) throw new Error(`${installedRoot}/package.json names no node entry`);
    return pathToFileURL(assertEntryInside(installedRoot, entry)).href;
  };
  const oursUrl = JSON.stringify(stage(prRoot, "ours"));
  const baseUrl = JSON.stringify(stage(baseRoot, "base"));
  const labels = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]];
  const engineRecords = verifyEngines(labels, { engines, baseRoot, prRoot, pin });
  // Rule (a) of the noise-robust breach-row gate: when the shipped artifacts
  // (kernel.core.wasm + every JS host file under dist/js) are byte-identical
  // between base and PR, a breach row cannot fail on a pure timing delta.
  const artifactsIdentical = engineRecords.ours.coreSha256 === engineRecords.base.coreSha256
    && engineRecords.ours.shippedSha256 === engineRecords.base.shippedSha256;
  const { attempt, rows: pass, rssSeeds, rowMs, decision } = measureRequired(labels,
    { work, gate, b2, noise: { identical: artifactsIdentical } }, prRoot);
  Object.assign(decision.metrics, {
    M2_fam2: { verdict: "na", reason: "two-family M2 awaits split loading" },
    M1b: { verdict: "follow-up", reason: "browser harness: bench/browser-metrics.mjs" },
    M1d: { verdict: "follow-up", reason: "monolith extra fetch is zero; split fetch from G-B1" },
  });
  // The construct workloads (owner decision 12/12) are measured once, after the retry loop, so their
  // timing cannot disturb the SZ-0b decision and a void retry does not re-time nine workloads.
  const workloads = runWorkloadComparison({ oursUrl, refUrl, work, gate, prRoot, deps: { run } });
  if (workloads.error) ownerNotices.push(`per-workload ratio gate could not measure: ${workloads.error}`);
  // A void SZ-0b run stays void; anything else passes only when both the SZ-0b metrics and every
  // construct workload stay under their ceiling.
  const verdict = decision.verdict === "void" ? "void"
    : decision.verdict === "pass" && workloads.verdict === "pass" ? "pass" : "fail";
  // SZ-A9 (OD12), info only: the plain kernel built once under tmp/no-snapshot/ is
  // measured against the snapshot kernel and the reference through the same
  // M1/M1c workloads. It runs after the gate so it cannot influence it, and every
  // failure is reported in results.json and the summary, never as a job failure.
  // OD12 removed the image: the plain build and the shipped build are the same kernel, so the A9
  // comparison would compare a build with itself. It is retired and says so in the summary.
  const snapshot = snapshotReport({ kind: "unavailable", reason: "retired by OD12: no snapshot image exists, the plain and shipped builds are the same kernel" });
  if (snapshot.error) ownerNotices.push(`SZ-A9 snapshot comparison failed at ${snapshot.stage ?? "unknown stage"}: ${snapshot.error} (info only, gating metrics unaffected)`);
  // M2x (deferred instantiation), info only: "new Bash() + first exec", after the gate so it cannot
  // influence it. A failure is reported in results.json and in the summary, never as a job failure.
  const fullTable = process.env.BENCH_FULL_TABLE === "true";
  const m2x = m2xReport(fullTable
    ? await runM2xComparison({ oursUrl, baseUrl, refUrl, work, gate, prRoot, deps: { run, dist } })
    : { kind: "unavailable", reason: "available with the full-table workflow dispatch" });
  if (m2x.error) ownerNotices.push(`M2x comparison failed at ${m2x.stage ?? "unknown stage"}: ${m2x.error} (info only, gating metrics unaffected)`);
  const sizes = fetch.referenceFileSizes(refRoot);
  const browserSizes = fetch.referenceBrowserSizes(refRoot);
  if (!browserSizes.entry) ownerNotices.push(`reference browser entry unresolved from package metadata; reporting the whole-package total only (OD1: caps do not move without a decision)`);
  const names = {};
  for (const [name, url] of [["ours", oursUrl], ["ref", refUrl]]) {
    try {
      const mod = await import(JSON.parse(url));
      names[name] = typeof mod.getCommandNames === "function" ? { via: "getCommandNames()", names: (await mod.getCommandNames()).slice().sort() }
        : Array.isArray(mod.COMMAND_NAMES) ? { via: "COMMAND_NAMES", names: mod.COMMAND_NAMES.slice().sort() }
        : { via: null, names: null, note: "no command-name list on the public API" };
    } catch (e) { names[name] = { via: null, names: null, note: String(e.message).slice(0, 160) }; }
  }
  decision.releaseReady &&= verdict === "pass";
  const result = {
    version: 2, slice: "SZ-BC2 B2", judgesFrom: from, attempt, verdict,
    baseSha: (process.env.GITHUB_BASE_SHA ?? "").trim() || null, commit: process.env.GITHUB_SHA ?? null,
    engineRecords, artifactsIdentical, metrics: pass, decision, rssSeeds, rowMs, required: b2.REQUIRED,
    fullTable, sampling: { M4: "L12 §5.3 Data/FS" },
    baseline: fullTable ? b2.baselineProposal(pass, decision) : null,
    runner: { runId: process.env.GITHUB_RUN_ID, runAttempt: process.env.GITHUB_RUN_ATTEMPT,
      os: process.platform, arch: process.arch, node: process.version, image: process.env.ImageVersion },
    workloads,
    snapshot,
    m2x,
    sizes: {
      totalRaw: sizes.raw, totalGzip: sizes.gzip, files: sizes.files.length,
      browserEntry: browserSizes.entry,
    },
    openBreaches: decision.openBreaches,
    ownerNotices, names: Object.fromEntries(Object.entries(names).map(([k, v]) => [k, { via: v.via, count: v.names?.length ?? null, note: v.note ?? null }])),
    commandNames: names,
  };
  writeFileSync(join(outDir, "results.json"), JSON.stringify(result, null, 2) + "\n");
  const md = renderMarkdown(result, { METRICS: b2.CAPS });
  writeFileSync(join(outDir, "summary.md"), md + "\n");
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, md + "\n");
  console.log(md);
  if (result.verdict !== "pass") process.exit(1);
}

export function renderMarkdown(r, work) {
  const fmt = (x, d = 3) => x === null || x === undefined ? "n/a" : typeof x === "number" ? x.toFixed(d) : x;
  const row = (m) => {
    const v = r.metrics[m] ?? {}, d = r.decision.metrics[m], cap = work.METRICS[m];
    return `| ${m} | ${fmt(v.ours, m === "M1" ? 1 : 3)} | ${fmt(v.base, m === "M1" ? 1 : 3)} | ${fmt(v.ref, m === "M1" ? 1 : 3)} | ${d.ratio === undefined ? "n/a" : d.ratio.toFixed(3)} (cap ${cap.ratioCap}) | ${cap.absolute ?? "set at G-0"} | ${d.verdict} |`;
  };
  const bl = r.baseline?.M1c ?? {};
  const open = r.openBreaches ?? r.decision?.openBreaches ?? [];
  const openLines = open.length === 0 ? ["Open breaches (G1 must close): none."]
    : ["Open breaches (G1 must close):", ...open.map((b) =>
      `- ${b.metric}: ours ${fmt(b.ours)} vs base ${fmt(b.base)}, ref ${fmt(b.ref)}, ratio to just-bash ${b.ratio?.toFixed(3)} (cap ${b.ratioCap}), absolute target ${b.absolute ?? "set at G-0"}, ceiling ${b.ceiling === undefined || b.ceiling === null ? "unpinned (OD15)" : fmt(b.ceiling)}${Number.isFinite(b.noiseMarginRel) ? `, breach-row noise margin ${(b.noiseMarginRel * 100).toFixed(1)}%${b.noiseMarginRel >= localGate.NOISE_CEILING_REL ? ` (clamped to the hard ${(localGate.NOISE_CEILING_REL * 100).toFixed(1)}% ceiling)` : ""}` : ""}`)];
  // Noise rows (rule (a)): shipped artifacts byte-identical to base, so the row's
  // base-vs-PR delta is a pure timing delta and cannot fail the job.
  const noiseRows = r.noise ?? r.decision?.noise ?? [];
  const noiseLines = noiseRows.length === 0 ? ["Noise rows (byte-identical shipped artifacts, timing delta only): none."]
    : ["Noise rows (byte-identical shipped artifacts, timing delta only):", ...noiseRows.map((n) =>
      `- ${n.metric}: ours ${fmt(n.ours)} vs base ${fmt(n.base)}, ref ${fmt(n.ref)}, ratio to just-bash ${n.ratio?.toFixed(3)} (cap ${n.ratioCap}), absolute target ${n.absolute ?? "set at G-0"}, noise margin ${Number.isFinite(n.marginRel) ? `${(n.marginRel * 100).toFixed(1)}%` : "n/a"}`)];
  // SZ-A9 info block: rendered after the table, never inside it and never part of
  // the verdict. A missing or failed comparison still prints one line.
  const s = r.snapshot ?? {};
  // M2x (deferred instantiation), info only: its own line, never in the table.
  const x = r.m2x ?? {};
  const m2xLines = m2xMeasured(x) ? [
    `M2x (deferred instantiation, info only): new Bash() + first exec(\"echo hi\") ours ${fmt(x.ours)} ms, base ${fmt(x.base)} ms, ref ${fmt(x.ref)} ms (samples: ${x.counts ? Object.entries(x.counts).map(([k, v]) => `${k} ${v}`).join(", ") : x.n ?? "?"}); construction and first exec counted together, no gate.`,
  ] : [`M2x unavailable: ${x.note ?? x.error ?? "no engine staged"}.`];
  const snapLines = snapshotMeasured(s) ? [
    `Snapshot comparison (SZ-A9, OD12, info only): M1 plain ${fmt(s.M1.plain, 1)} ms vs snapshot ${fmt(s.M1.snapshot, 1)} ms (ref ${fmt(s.M1.ref, 1)} ms), delta ${fmt(s.M1.deltaMs, 1)} ms, cap ${fmt(s.M1.cap, 1)} ms; M1c plain ${fmt(s.M1c?.plain)} ms vs snapshot ${fmt(s.M1c?.snapshot)} ms (ref ${fmt(s.M1c?.ref)} ms).`,
    `Plain kernel: ${s.plainOut ?? "?"}; snapshot kernel: ${s.snapshotOut ?? "?"}. Keep/drop per OD12.`,
  ] : [`Snapshot comparison unavailable: ${s.note ?? s.error ?? "no build"}.`];
  // Construct workloads (owner decision 12/12): the table the check suites used to assert, now
  // judged against the pinned just-bash on this runner. A missing block still prints one line.
  const w = r.workloads ?? {};
  const wlRows = Array.isArray(w.rows) ? w.rows : [];
  const wlLines = wlRows.length === 0 ? [`Construct workloads vs just-bash unavailable: ${w.error ?? "no measurement"}.`] : [
    "## Construct workloads vs just-bash 3.6.0",
    `Gate: ${w.verdict} (${wlRows.filter((x) => x.verdict === "pass").length}/${wlRows.length} under their ceiling).`,
    "",
    "| Workload | Ours (median) | just-bash (median) | Ratio | Ceiling | Verdict |",
    "|---|---|---|---|---|---|",
    ...wlRows.map((x) => `| ${x.id} | ${fmt(x.ours)} ms | ${fmt(x.ref)} ms | ${fmt(x.ratio, 3)} | ${x.ceiling} | ${x.verdict} |`),
    `Pattern strip/replace stays linear: 50 KiB is ${fmt(w.growth?.growth, 2)}x the 10 KiB median (cap ${w.growth?.cap ?? "?"}x, ${w.growth?.verdict ?? "?"}).`,
  ];
  return [`## ${r.slice ?? "SZ-0b"} speed baseline`, ``,
    `Judges: ${r.judgesFrom}. Attempts: ${r.attempt}. Verdict: **${r.verdict}**.`,
    `Shipped artifacts (kernel.core.wasm + JS host files under dist/js, sha256) byte-identical to base: ${r.artifactsIdentical === true ? "yes" : r.artifactsIdentical === false ? "no" : "unknown"}.`,
    r.required ? `Pending reference records for B3 are ${r.decision.pending.join(", ") || "none"}. M5 is in bytes. Other values are in ms.` :
    `G-0 baseline proposal (freeze RECORDED.M1c at OD14): M1c reference ${fmt(bl.ref)} ms, ours ${fmt(bl.ours)} ms, base ${fmt(bl.base)} ms.`,
    "M2 covers zero loaded families; two-family M2, M1b and M1d are follow-up/provisional (OD14 freezes M1b/M1d at G-0).", ``,
    "| Metric | Ours (PR) | Base | Reference | Ratio PR/ref | Absolute target | Verdict |",
    "|---|---|---|---|---|---|---|",
    ...(r.required ?? ["M1", "M2", "M3a", "M1c"]).map(row),
    "| M2 (2 families) | n/a | n/a | n/a | — | 0.20 ms | na |",
    "| M1b | follow-up | follow-up | follow-up | provisional 0.50x | set at G-0 | follow-up |",
    "| M1d | follow-up | follow-up | follow-up | provisional 0.50x | set at G-0 | follow-up |", ``,
    ...snapLines, ...m2xLines, ``,
    ...wlLines, ``,
    ...openLines, ``,
    ...noiseLines, ``,
    `Reference just-bash@3.6.0: ${r.sizes.files} shipped files, total JS ${r.sizes.totalRaw} B raw / ${r.sizes.totalGzip} B gzip; browser entry ${r.sizes.browserEntry ?? "?"} (from package.json metadata only).`,
    `Command names: ours via ${r.names.ours?.via ?? "?"} (${r.names.ours?.count ?? "?"}), ref via ${r.names.ref?.via ?? "?"} (${r.names.ref?.count ?? "?"}).`,
    ...r.ownerNotices.map((n) => `Owner notice: ${n}`)].join("\n");
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main().catch((e) => { console.error(`bench failed: ${e.message}`); process.exit(1); });
