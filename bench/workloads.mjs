// SZ-0b bench workloads, oracle outputs and speed caps (spec SZ §8.3, Annex H).
// The gate scripts and these workloads are taken from the base commit in CI, so a
// PR cannot weaken what judges it. Only the reference public API is ever called.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { repoRoot } from "../tools/lib.mjs";

/** Owner-given reference constants (SZ §1.1): composition unknown to this lane. */
export const JB = Object.freeze({ TOTAL: 353000, EAGER: 138000 });

/** Reference values recorded for validity bands (Annex H; SZ §8.3). Null means the
 * G-0 run has not frozen the value yet (OD14); the runner publishes the measured
 * proposal in results.json, and validity applies from the run after the freeze. */
// Reference values recorded on the GitHub runner at G-0 (the midpoint of the first two CI runs of PR #84:
// M1 128.3/166.1, M2 0.314/0.417, M3a 0.377/0.524, M1c 0.588/0.776 ms). The Annex H values (118.8, 0.37, 0.35)
// were taken on another machine; validity (0.6x-1.25x) must compare like with like. M1b/M1d stay at OD14.
export const RECORDED = Object.freeze({ M1: 146, M2: 0.36, M3a: 0.44, M1c: 0.68, M1b: null, M1d: null });

/** Per-metric speed rule inputs. absolute null = provisional: recorded at G-0, never fails. */
export const METRICS = Object.freeze({
  M1: { ratioCap: 0.21, absolute: 25, floor: "ms", recorded: RECORDED.M1 },
  M2: { ratioCap: 0.54, absolute: 0.20, floor: "subMs", recorded: RECORDED.M2 },
  M3a: { ratioCap: 0.20, absolute: 0.070, floor: "subMs", recorded: RECORDED.M3a },
  M1c: { ratioCap: 0.50, absolute: 3.0, floor: "ms", recorded: RECORDED.M1c, floorRef: 6.0 },
  M1b: { ratioCap: 0.50, absolute: null, floor: "ms", recorded: RECORDED.M1b, provisional: true },
  M1d: { ratioCap: 0.50, absolute: null, floor: "ms", recorded: RECORDED.M1d, provisional: true },
});

/** Open-breach ceiling, per metric: the RECORDED/base value at the moment the
 * breach first appeared. An open breach passes only while ours <= ceiling +
 * FLOOR[floor]; a moving `base` would let sequential PRs compound. Null = not
 * pinned yet (OD15): the ratchet then uses the moving base, still fail closed. */
export const OPEN_BREACH_CEILING = Object.freeze({ M1: null, M2: null, M3a: null, M1c: null, M1b: null, M1d: null });

/** Cold-start probe: import, construct, first exec. Timed only on oracle output. */
export const M1_SOURCE = "echo hi";
export const M1_EXPECT = Object.freeze({ stdout: "hi\n", stderr: "", exitCode: 0 });

/** SZ-A9 snapshot comparison (OD12), info only: the same M1/M1c workloads run
 * against the plain kernel (`SZ_NO_SNAPSHOT=1`, artefacts under `tmp/no-snapshot/`)
 * and the snapshot kernel (`dist/`) and the reference. The snapshot is dropped
 * whenever M1 stays under its absolute cap (25 ms) without it, regardless of the
 * delta; nothing here feeds the gate. */
export const SNAPSHOT = Object.freeze({
  env: "SZ_NO_SNAPSHOT",
  build: "tools/build.mjs",
  plainOut: "tmp/no-snapshot",
  snapshotOut: "dist",
});

/** M1c probe: first exec of a not-yet-run command in a warm shell, load included
 * (SZ §8.3). Every command still ships in the monolith, so no family is unloaded
 * yet; the closest measurable analog is the first exec of a builtin-family command
 * (`wc`) in a shell warmed by `echo` runs, which is the method RECORDED.M1c was
 * measured with (be7a7eb). Revisit at G-B1 when families split. */
export const M1C_WARM_SOURCE = "echo m1c-warm";
export const M1C_WARM_EXPECT = "m1c-warm\n";
export const M1C_SOURCE = "echo m1c-probe | wc -c";
/** Byte count of "m1c-probe\n". wc padding differs across engines, so the M1c oracle
 * asserts exit 0 and this count modulo padding, not exact bytes. */
export const M1C_BYTES = 10;

export function assertM1cOracle(result, engine) {
  if (result?.exitCode !== 0 || !new RegExp(`^\\s*${M1C_BYTES}\\s*$`).test(result?.stdout ?? "")) {
    throw new Error(`${engine} oracle mismatch on ${JSON.stringify(result)}`);
  }
}

export function assertOracle(result, expect, engine) {
  if (result?.stdout !== expect.stdout || result?.stderr !== expect.stderr || result?.exitCode !== expect.exitCode) {
    throw new Error(`${engine} oracle mismatch on ${JSON.stringify(result)}`);
  }
}

/** Cold-process program shared by every engine; prints one JSON line. */
export function coldProgram(entryUrl) {
  return [
    "const s = performance.now();",
    `const { Bash } = await import(${entryUrl});`,
    "const i = performance.now();",
    "const bash = new Bash();",
    "const c = performance.now();",
    `const r = await bash.exec(${JSON.stringify(M1_SOURCE)});`,
    "const e = performance.now();",
    `if (r.stdout !== ${JSON.stringify(M1_EXPECT.stdout)} || r.stderr !== "" || r.exitCode !== 0) throw new Error("oracle mismatch");`,
    'console.log(JSON.stringify({ tImport: i - s, tNew: c - i, tExec: e - c, tCold: e - s }));',
  ].join("\n");
}

export function referencePin(root = repoRoot) {
  return JSON.parse(readFileSync(join(root, "bench", "pins.json"), "utf8")).reference;
}

/** Discarded warm-up iterations before timing (tools/measure-l2.mjs; PR #84). */
export const WARMUP_CALLS = 20;
/** M2/M3a sampling floor: at least 1,000 samples over 2 s, per engine. */
export const WARM_MS = 2000, WARM_CALLS = 1000;
/** M1c samples: first execs of a not-yet-run command, one per fresh shell. */
export const M1C_SAMPLES = 300, M1C_WARMUP_CALLS = 5;

/** Timing method per metric, restored from 038a6ab (the commit that recorded
 * RECORDED from CI runs; M1c's method is be7a7eb). RECORDED validity (§8.3)
 * requires the reference on the runner to sit within 0.6x-1.25x of the recorded
 * value, so the method is part of the record: PR #89 moved M2/M3a into one
 * interleaved isolate and made M1c a fresh-process cold start, and every run
 * went void (M2 ref 0.672 vs 0.36, M3a 0.831 vs 0.44, M1c 30.5 vs 0.68 ms).
 * Changing this method again requires re-recording RECORDED, which the owner
 * keeps frozen at OD14. Each engine is still measured in its own process and
 * its own loop; only the ORDER between engines is round-robin. */
export function steadyOp(kind, tag = "") {
  return kind === "M2" ? `new Bash${tag}()` : `await bash${tag}.exec("echo hi")`;
}

/** One engine's steady-state sample loop for M2/M3a (038a6ab `warmProgram`):
 * import, setup, 20 discarded iterations, GC, then time every operation until
 * both 1,000 samples and 2 s are reached. Prints one JSON array of samples. */
export function warmProgram(url, kind) {
  const setup = kind === "M3a"
    ? `const { Bash } = await import(${url}); const bash = new Bash(); { const r = await bash.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error("oracle mismatch"); }`
    : `const { Bash } = await import(${url});`;
  const op = steadyOp(kind);
  return [setup, `for (let i = 0; i < ${WARMUP_CALLS}; i++) { ${op}; }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = [];",
    `const t0 = performance.now(); while (samples.length < ${WARM_CALLS} || performance.now() - t0 < ${WARM_MS}) { const f = performance.now(); ${op}; samples.push(performance.now() - f); }`,
    "console.log(JSON.stringify(samples));"].join("\n");
}

/** One engine's M1c sample loop (038a6ab `warmProgram`, kind M1c): the shell is
 * warmed by 20 discarded `echo m1c-warm` execs, then every sample builds a fresh
 * shell, warms it with five more of the same command, and times the FIRST exec
 * of the target command only. The loading work stays in each sample: a fresh
 * shell per sample is what RECORDED.M1c measured, not a fresh process. */
export function m1cWarmProgram(url) {
  return [
    `const { Bash } = await import(${url});`,
    `const bash = new Bash();`,
    `for (let i = 0; i < ${WARMUP_CALLS}; i++) { const r = await bash.exec(${JSON.stringify(M1C_WARM_SOURCE)}); if (r.stdout !== ${JSON.stringify(M1C_WARM_EXPECT)} || r.exitCode !== 0) throw new Error("oracle mismatch"); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = [];",
    // The cap makes a runaway loop fail instead of hanging the bench job.
    `while (samples.length < ${M1C_SAMPLES}) { if (samples.length > ${M1C_SAMPLES * 2}) throw new Error("M1c sample loop overrun"); const b = new Bash(); for (let i = 0; i < ${M1C_WARMUP_CALLS}; i++) await b.exec(${JSON.stringify(M1C_WARM_SOURCE)}); const s = performance.now(); const r = await b.exec(${JSON.stringify(M1C_SOURCE)}); samples.push([performance.now() - s, r.exitCode === 0 && /^\\s*${M1C_BYTES}\\s*$/.test(r.stdout)]); }`,
    'if (samples.some((s) => !s[1])) throw new Error("oracle mismatch"); console.log(JSON.stringify(samples.map((s) => s[0])));',
  ].join("\n");
}

/** The program for one engine and one warm metric: M2/M3a through warmProgram,
 * M1c through m1cWarmProgram. Prints one JSON array of samples. */
export function engineProgram(kind, url) {
  if (kind === "M1c") return m1cWarmProgram(url);
  return warmProgram(url, kind);
}

/** M2x (deferred instantiation, info only): "new Bash() + first exec". The owner requires the total cost
 * of construction plus the first execution to be reported openly, because `new Bash()` no longer
 * instantiates the kernel: the deferral moves work from M2 to the first `exec` and changes neither total.
 * Every sample times `new Bash()` and its first `exec` together, after 20 discarded iterations to
 * keep the loop warm and the Wasm instantiation out of the first real sample. Nothing here feeds a gate:
 * this kind is measured by `m2xReport` next to the table, never by `decideSpeed`. */
export const M2X_WARMUP_CALLS = WARMUP_CALLS;

export function m2xWarmProgram(url) {
  const source = JSON.stringify(M1_SOURCE);
  return [
    `const { Bash } = await import(${url});`,
    `for (let i = 0; i < ${M2X_WARMUP_CALLS}; i++) { const b = new Bash(); await b.exec(${source}); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = [];",
    `const start = performance.now(); while (samples.length < ${WARM_CALLS} || performance.now() - start < ${WARM_MS}) { const f = performance.now(); const b = new Bash(); const r = await b.exec(${source}); const ms = performance.now() - f; if (r.stdout !== ${JSON.stringify(M1_EXPECT.stdout)} || r.exitCode !== 0) throw new Error("oracle mismatch"); samples.push(ms); }`,
    "console.log(JSON.stringify(samples));",
  ].join("\n");
}

/** Per-workload construct gate (owner decision 12/12: "la vraie comparaison est avec just bash").
 * The L4 and L5 construct workloads used to be timed in test/l4-perf.test.mjs and
 * test/l5-perf.test.mjs against an absolute latency and a JavaScript calibration loop; they now
 * run here, where the pinned just-bash 3.6.0 is staged next to our packed build, and every
 * workload is judged by ours/just-bash on the same runner. The check suite keeps the same
 * scripts as plain functional cases, so this table is the single definition of a workload.
 *
 * Ceilings are derived from local measurements of main (this branch only touches bench/ and
 * test/, so its kernel is main's): six campaigns of this module's program on a 32-CPU machine
 * with node 22 (two batches of three, load average 16-38), each campaign giving ours/just-bash
 * from the pooled medians. A ceiling is the WORST observed ratio times PERF_MARGIN, rounded up to
 * three decimals, so the margin is the whole allowance over the worst local observation. The ratio
 * is the steadier quantity: over the six campaigns the absolute medians moved by 1.4x-1.8x while
 * the per-workload ratios moved by 1.15x-1.56x, which is what makes a shared runner judgeable at
 * all. A 1.7x slowdown of ours, or a reference that runs 1.7x faster than the worst local one,
 * still fails. `local:` on each row is that worst ratio and `ceiling` is exactly
 * ceil(local x PERF_MARGIN) at three decimals, which test/bench-workload-gate.test.mjs recomputes per
 * row; that rule is what corrected `l4-parameter-ops` from 0.433 to 0.434 (0.255 x 1.7 = 0.4335). */
export const PERF_MARGIN = 1.7;
/** Interleaved rounds over the two engines, and the discarded and kept iterations of each. */
export const PERF_ROUNDS = 3;
export const PERF_WARMUP = 2;
export const PERF_SAMPLES = 5;

/** 500 files across 25 directories: the globstar workload's tree. */
function treeFiles() {
  const files = {};
  for (let d = 0; d < 25; d++) for (let f = 0; f < 20; f++) files[`/tree/d${d}/f${f}.txt`] = "x";
  return files;
}

/** `big` holds `n` bytes of "ba" repeated: the pattern strip/replace subject. */
const bigBytes = (n) => ({ env: { big: "ba".repeat(n) } });

/** The construct workloads, per lot. `expect` is the oracle every engine must reproduce (the
 * check suite asserts it too, and the bench re-checks it on every timed iteration). */
export const PERF_WORKLOADS = Object.freeze([
  { id: "l4-arithmetic", lot: "l4", title: "arithmetic, 1 000 loop turns",
    script: "s=0; for ((i=0;i<1000;i++)); do (( s += (i * 3 + 7) ^ (i >> 1) )); done; echo $s",
    expect: "1514300\n",
    local: 0.378, ceiling: 0.643 },
  { id: "l4-parameter-ops", lot: "l4", title: "parameter ops, 167 turns of six expansions",
    script: "v=\"prefix-middle-suffix\"; for ((i=0;i<167;i++)); do x=${v:-d}${#v}${v:2:5}${v#pre}${v/mid/X}${v^^}; done; echo $x",
    expect: "prefix-middle-suffix20efix-fix-middle-suffixprefix-Xdle-suffixPREFIX-MIDDLE-SUFFIX\n",
    local: 0.255, ceiling: 0.434 },
  { id: "l4-pattern-strip-50k", lot: "l4", title: "pattern strip/replace on 50 KiB",
    script: "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}",
    expect: "0 1 51200\n",
    options: bigBytes(25600),
    local: 0.0085, ceiling: 0.015 },
  { id: "l4-pattern-strip-10k", lot: "l4", title: "pattern strip/replace on 10 KiB",
    script: "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}",
    expect: "0 1 10240\n",
    options: bigBytes(5120),
    local: 0.0153, ceiling: 0.027 },
  { id: "l4-brace-sequence", lot: "l4", title: "brace sequence of 5 000 words",
    script: "x=({1..5000}); echo ${#x[@]}",
    expect: "5000\n",
    local: 0.904, ceiling: 1.537 },
  { id: "l4-pathname-globstar", lot: "l4", title: "pathname globstar over 500 files",
    script: "shopt -s globstar; x=(/tree/**/*.txt); echo ${#x[@]}",
    expect: "500\n",
    options: { files: treeFiles() },
    local: 0.351, ceiling: 0.597 },
  { id: "l4-command-substitution", lot: "l4", title: "command substitution, 200 turns",
    script: "for ((i=0;i<200;i++)); do x=$(echo \"$i\"); done; echo $x",
    expect: "199\n",
    local: 0.0757, ceiling: 0.129 },
  { id: "l5-function-calls", lot: "l5", title: "1 000 function calls with 2 arguments and one local",
    script: "f() { local x=$1; s=$x$2; }; for ((i=0;i<1000;i++)); do f a b; done; echo $s",
    expect: "ab\n",
    local: 0.174, ceiling: 0.296 },
  { id: "l5-eval", lot: "l5", title: "1 000 eval 'x=$((x+1))'",
    script: "x=0; for ((i=0;i<1000;i++)); do eval 'x=$((x+1))'; done; echo $x",
    expect: "1000\n",
    local: 0.312, ceiling: 0.531 },
]);

/** The L4 linearity requirement (50 KiB under 8x the 10 KiB median) as a ratio of two medians of
 * ours: scale-invariant, so it carries no absolute latency and needs no reference term. */
export const PERF_GROWTH = Object.freeze({ small: "l4-pattern-strip-10k", large: "l4-pattern-strip-50k", cap: 8 });

/** One engine's program over every workload: a fresh shell per workload, PERF_WARMUP discarded
 * iterations, then PERF_SAMPLES timed ones. The oracle is re-checked after the clock stops on
 * every iteration, so a timed run that diverges fails closed instead of comparing two different
 * programs. Prints one JSON object mapping each workload id to its sample array. */
export function perfProgram(url) {
  const table = JSON.stringify(PERF_WORKLOADS.map(({ id, script, expect, options }) => [id, script, expect, options ?? null]));
  const check = "if (r.exitCode !== 0 || r.stderr !== \"\" || r.stdout !== expect) throw new Error(`${id}: oracle mismatch: ${JSON.stringify({ stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode })}`);";
  return [
    `const { Bash } = await import(${url});`,
    `const table = ${table};`,
    "const out = {};",
    "for (const [id, script, expect, options] of table) {",
    "  const bash = new Bash(options ?? undefined);",
    `  for (let i = 0; i < ${PERF_WARMUP}; i++) { const r = await bash.exec(script); ${check} }`,
    "  const xs = [];",
    `  for (let i = 0; i < ${PERF_SAMPLES}; i++) { const t = performance.now(); const r = await bash.exec(script); xs.push(performance.now() - t); ${check} }`,
    "  out[id] = xs;",
    "}",
    "console.log(JSON.stringify(out));",
  ].join("\n");
}
