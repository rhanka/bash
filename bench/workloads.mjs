// SZ-0b bench workloads, oracle outputs and speed caps (spec SZ §8.3, Annex H).
// The gate scripts and these workloads are taken from the base commit in CI, so a
// PR cannot weaken what judges it. Only the reference public API is ever called.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { repoRoot } from "../tools/lib.mjs";

/** Owner-given reference constants (SZ §1.1): composition unknown to this lane. */
export const JB = Object.freeze({ TOTAL: 353000, EAGER: 138000 });

/** Reference values recorded for validity bands (Annex H; SZ §8.3). Null means the
 * G-0 baseline of this slice is the first record; validity applies from the next run. */
export const RECORDED = Object.freeze({ M1: 118.8, M2: 0.37, M3a: 0.35, M1c: null, M1b: null, M1d: null });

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

/** M1c probe: first exec of a command in a warm shell, load included. */
export const M1C_SOURCE = "echo m1c-probe";
export const M1C_EXPECT = Object.freeze({ stdout: "m1c-probe\n", stderr: "", exitCode: 0 });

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
// 1,000 samples over 2 s (M1c: 300 first-execs of a fresh shell). M_host is not
// assumed of the reference public API, so warm sampling covers M2/M3a/M1c only.
export function warmProgram(url, kind) {
  const setup = kind === "M3a"
    ? `const { Bash } = await import(${url}); const bash = new Bash(); { const r = await bash.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error("oracle mismatch"); }`
    : `const { Bash } = await import(${url});`;
  const op = kind === "M2" ? "new Bash()" : kind === "M3a" ? 'await bash.exec("echo hi")'
    : `{ const b = new Bash(); const s = performance.now(); const r = await b.exec(${JSON.stringify(M1C_SOURCE)}); samples.push([performance.now() - s, r.stdout === ${JSON.stringify(M1C_EXPECT.stdout)} && r.exitCode === 0]); }`;
  const discard = kind === "M1c" ? `{ const b = new Bash(); await b.exec(${JSON.stringify(M1C_SOURCE)}); }` : `${op};`;
  return [setup, `for (let i = 0; i < 20; i++) { ${discard} }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = [];",
    kind === "M1c" ? `while (samples.length < 300) ${op}`
      : `const t0 = performance.now(); while (samples.length < 1000 || performance.now() - t0 < 2000) { const f = performance.now(); ${op}; samples.push(performance.now() - f); }`,
    kind === "M1c" ? 'if (samples.some((s) => !s[1])) throw new Error("oracle mismatch"); console.log(JSON.stringify(samples.map((s) => s[0])));'
      : "console.log(JSON.stringify(samples));"].join("\n");
}
