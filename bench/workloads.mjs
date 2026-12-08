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

/** In-isolate interleaved warm measurement for M2/M3a (SZ §8.3): one process
 * imports every engine, warms 20 discarded iterations per engine, GCs, then
 * samples round-robin with per-round shuffling so ours/base/ref share
 * thermal/turbo conditions. This is what RECORDED measured (TurboFan-warmed
 * in-isolate samples); a subprocess-per-sample cold start shifts just-bash
 * outside the 0.6x–1.25x validity band. Prints one JSON object of sample
 * arrays, one array per engine name. */
export function warmInterleavedProgram(entries, kind, rounds = 90) {
  if (!Array.isArray(entries) || entries.length === 0) throw new Error("warmInterleavedProgram: entries must be non-empty");
  const names = entries.map(([n]) => n);
  const lines = [];
  for (const [name, url] of entries) {
    lines.push(`const { Bash: Bash_${name} } = await import(${url});`);
    if (kind === "M3a") lines.push(`const bash_${name} = new Bash_${name}(); { const r = await bash_${name}.exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error(${JSON.stringify(name)} + " oracle mismatch"); }`);
  }
  for (const [name] of entries) {
    const op = kind === "M2" ? `new Bash_${name}()` : `await bash_${name}.exec("echo hi")`;
    lines.push(`for (let i = 0; i < 20; i++) { ${op}; }`);
  }
  lines.push("if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }");
  lines.push(`const samples = Object.fromEntries(${JSON.stringify(names)}.map(n => [n, new Array(${rounds})]));`);
  lines.push("let s = 1; const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);");
  lines.push(`for (let r = 0; r < ${rounds}; r++) {`);
  lines.push(`  const order = ${JSON.stringify(names)}.slice();`);
  lines.push("  for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }");
  lines.push("  for (const name of order) {");
  for (const [name] of entries) {
    const op = kind === "M2" ? `new Bash_${name}()` : `await bash_${name}.exec("echo hi")`;
    lines.push(`    if (name === ${JSON.stringify(name)}) { const f = performance.now(); ${op}; samples[${JSON.stringify(name)}][r] = performance.now() - f; }`);
  }
  lines.push("  }");
  lines.push("}");
  lines.push("console.log(JSON.stringify(samples));");
  return lines.join("\n");
}

/** Single M1c sample in a fresh isolate: fresh process per sample, GC before
 * timing, so module/Wasm load plus the first exec of a not-yet-run command
 * in a warmed shell is timed every sample, not only on sample 0. Prints one
 * JSON number. */
export function m1cSingleProgram(url) {
  return [
    `const { Bash } = await import(${url});`,
    `const bash = new Bash();`,
    `for (let i = 0; i < 5; i++) { const r = await bash.exec(${JSON.stringify(M1C_WARM_SOURCE)}); if (r.stdout !== ${JSON.stringify(M1C_WARM_EXPECT)} || r.exitCode !== 0) throw new Error("oracle mismatch"); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    `const s = performance.now(); const r = await bash.exec(${JSON.stringify(M1C_SOURCE)}); const t = performance.now() - s;`,
    `if (r.exitCode !== 0 || !/^\\s*${M1C_BYTES}\\s*$/.test(r.stdout)) throw new Error("oracle mismatch"); console.log(JSON.stringify(t));`,
  ].join("\n");
}
