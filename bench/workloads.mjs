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

/** Cold-start probe: import, construct, first exec. Timed only on oracle output. */
export const M1_SOURCE = "echo hi";
export const M1_EXPECT = Object.freeze({ stdout: "hi\n", stderr: "", exitCode: 0 });

/** M1c probe: first exec of a not-yet-run command in a warm shell, load included
 * (SZ §8.3). Every command still ships in the monolith, so no family is unloaded
 * yet; the closest measurable analog is the first exec of a builtin-family command
 * (`wc`) in a shell warmed by `echo` runs. Revisit at G-B1 when families split. */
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

// Same protocol as tools/measure-l2.mjs: 20 discarded iterations, then at least
// 1,000 samples over 2 s (M1c: 300 first execs of a not-yet-run command, each in a
// fresh shell warmed by echo runs). M_host is not assumed of the reference public
// API, so warm sampling covers M2/M3a/M1c only. Sample arrays are preallocated
// so the timed loop never resizes.
export function warmProgram(url, kind) {
  if (kind === "M1c") return [
    `const { Bash } = await import(${url});`,
    `const bash = new Bash();`,
    `for (let i = 0; i < 20; i++) { const r = await bash.exec(${JSON.stringify(M1C_WARM_SOURCE)}); if (r.stdout !== ${JSON.stringify(M1C_WARM_EXPECT)} || r.exitCode !== 0) throw new Error("oracle mismatch"); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = new Array(300); let n = 0;",
    `while (n < 300) { const b = new Bash(); for (let i = 0; i < 5; i++) await b.exec(${JSON.stringify(M1C_WARM_SOURCE)}); const s = performance.now(); const r = await b.exec(${JSON.stringify(M1C_SOURCE)}); samples[n++] = [performance.now() - s, r.exitCode === 0 && /^\\s*${M1C_BYTES}\\s*$/.test(r.stdout)]; }`,
    'if (samples.some((s) => !s[1])) throw new Error("oracle mismatch"); console.log(JSON.stringify(samples.map((s) => s[0])));',
  ].join("\n");
  const setup = kind === "M3a"
    ? `const { Bash } = await import(${url}); const bash = new Bash(); { const r = await bash.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error("oracle mismatch"); }`
    : `const { Bash } = await import(${url});`;
  const op = kind === "M2" ? "new Bash()" : 'await bash.exec("echo hi")';
  return [setup, `for (let i = 0; i < 20; i++) { ${op}; }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = new Array(1000); let n = 0;",
    `const t0 = performance.now(); while (n < 1000 || performance.now() - t0 < 2000) { if (n === samples.length) samples.length = Math.min(samples.length * 2, 100000); const f = performance.now(); ${op}; samples[n++] = performance.now() - f; }`,
    "console.log(JSON.stringify(samples.slice(0, n)));"].join("\n");
}

/** Single M2/M3a sample in a fresh child process: warmup then one timed op.
 * The caller interleaves ours/base/ref across rounds so no engine gets fresh
 * thermal/turbo headroom. Prints one JSON number. */
export function warmSingleProgram(url, kind) {
  const setup = kind === "M3a"
    ? `const { Bash } = await import(${url}); const bash = new Bash(); { const r = await bash.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error("oracle mismatch"); }`
    : `const { Bash } = await import(${url});`;
  const op = kind === "M2" ? "new Bash()" : 'await bash.exec("echo hi")';
  return [setup, `for (let i = 0; i < 20; i++) { ${op}; }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    `const f = performance.now(); ${op}; console.log(JSON.stringify(performance.now() - f));`].join("\n");
}

/** Single M1c sample in a fresh isolate: module/Wasm load plus the first exec
 * of a not-yet-run command in a warmed shell. Called once per sample round so
 * loading is timed every sample, not only on sample 0. Prints one JSON number. */
export function m1cSingleProgram(url) {
  return [
    `const { Bash } = await import(${url});`,
    `const bash = new Bash();`,
    `for (let i = 0; i < 5; i++) { const r = await bash.exec(${JSON.stringify(M1C_WARM_SOURCE)}); if (r.stdout !== ${JSON.stringify(M1C_WARM_EXPECT)} || r.exitCode !== 0) throw new Error("oracle mismatch"); }`,
    `const s = performance.now(); const r = await bash.exec(${JSON.stringify(M1C_SOURCE)}); const t = performance.now() - s;`,
    `if (r.exitCode !== 0 || !/^\\s*${M1C_BYTES}\\s*$/.test(r.stdout)) throw new Error("oracle mismatch"); console.log(JSON.stringify(t));`,
  ].join("\n");
}
