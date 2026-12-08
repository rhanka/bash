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

/** M1c probe: first exec of a not-yet-run command in a warm shell, load included
 * (SZ §8.3). Every command still ships in the monolith, so no family is unloaded
 * yet; the closest measurable analog is the first exec of a builtin-family command
 * (`wc`) in a shell that already exists. The shell counts as warm -- imported and
 * constructed -- but no exec runs before the timed one: see m1cSingleProgram for
 * why the RECORDED.M1c method forbids a warm-up exec. Revisit at G-B1 when
 * families split. */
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

/** Steady-state warm-up shared by every timed workload: warm until BOTH bounds
 * are reached, 2 s and 1,000 calls (tools/measure-l2.mjs steady process), so the
 * timed rounds only see V8's tiered code, the same state RECORDED sampled. */
export const WARM_MS = 2000, WARM_CALLS = 1000;
/** Timed interleaved rounds; at least 300 (Annex H) per metric. */
export const MIN_ROUNDS = 300;
/** M1c samples: one fresh process each, so this is a process count, not a round
 * count (300 single-sample processes would triple the bench job for a median). */
export const M1C_SAMPLES = 100;
/** In-isolate interleaved warm measurement for M2/M3a (SZ §8.3): one process
 * imports every engine, warms each engine to the steady state above, GCs, then
 * samples round-robin with per-round shuffling so ours/base/ref share
 * thermal/turbo conditions. This is what RECORDED measured (TurboFan-warmed
 * in-isolate samples); a subprocess-per-sample cold start shifts just-bash
 * outside the 0.6x–1.25x validity band. `seed` drives the round shuffle so a
 * retry explores a different order. Prints one JSON object of sample arrays,
 * one array per engine name. */
export function warmInterleavedProgram(entries, kind, rounds = MIN_ROUNDS, seed = 1) {
  if (!Array.isArray(entries) || entries.length === 0) throw new Error("warmInterleavedProgram: entries must be non-empty");
  if (!Number.isInteger(rounds) || rounds < MIN_ROUNDS) throw new Error(`warmInterleavedProgram: rounds ${rounds} < ${MIN_ROUNDS}`);
  const names = entries.map(([n]) => n);
  const warmOp = (name) => kind === "M2" ? `new Bash_${name}()` : `await bash_${name}.exec("echo hi")`;
  const lines = [];
  for (const [name, url] of entries) {
    lines.push(`const { Bash: Bash_${name} } = await import(${url});`);
    if (kind === "M3a") lines.push(`const bash_${name} = new Bash_${name}(); { const r = await bash_${name}.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error(${JSON.stringify(name)} + " oracle mismatch"); }`);
  }
  for (const [name] of entries) {
    lines.push(`{ let n = 0; const w = performance.now(); while (n < ${WARM_CALLS} || performance.now() - w < ${WARM_MS}) { ${warmOp(name)}; n++; } }`);
  }
  lines.push("if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }");
  lines.push(`const samples = Object.fromEntries(${JSON.stringify(names)}.map(n => [n, new Array(${rounds})]));`);
  lines.push(`let s = ${seed >>> 0}; const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);`);
  lines.push(`for (let r = 0; r < ${rounds}; r++) {`);
  lines.push(`  const order = ${JSON.stringify(names)}.slice();`);
  lines.push("  for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }");
  lines.push("  for (const name of order) {");
  for (const [name] of entries) {
    lines.push(`    if (name === ${JSON.stringify(name)}) { const f = performance.now(); ${warmOp(name)}; samples[${JSON.stringify(name)}][r] = performance.now() - f; }`);
  }
  lines.push("  }");
  lines.push("}");
  lines.push("console.log(JSON.stringify(samples));");
  return lines.join("\n");
}

/** M1c sample in a fresh isolate: import, `new Bash()`, GC, then time the FIRST
 * exec only, after zero prior execs. SZ §8.3 defines M1c as the first exec of a
 * command from an unloaded family in a warm shell: the shell is warm (built) but
 * unexecuted; the warm-up `echo` used until the third review ran tiered code.
 * bench/run.mjs measured M1c as fresh-isolate first execs, the protocol here. */
export function m1cSingleProgram(url) {
  return [
    `const { Bash } = await import(${url});`,
    `const bash = new Bash();`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    `const s = performance.now(); const r = await bash.exec(${JSON.stringify(M1C_SOURCE)}); const t = performance.now() - s;`,
    `if (r.exitCode !== 0 || !/^\\s*${M1C_BYTES}\\s*$/.test(r.stdout)) throw new Error("oracle mismatch"); console.log(JSON.stringify(t));`,
  ].join("\n");
}
