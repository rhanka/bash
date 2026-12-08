// Spike B1 probe (SZ §9.2 table G-B1): the G-B1 criteria the SZ-0b baseline
// cannot reach yet, measured INFO ONLY at the end of a bench run. Nothing here
// enters `decision` or the job status: the report is its own object, and every
// row is a target comparison, never a verdict. Targets: M4 <= 1.05x, M2 with the
// families loaded <= 0.20 ms, M1c of a first family call <= 3.0 ms, RSS <= the
// monolith + 0.5 MB. The split side runs on the loader APIs guarded below.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { resolveNodeEntry } from "./fetch-engines.mjs";

export const GATE = Object.freeze({ m4: 1.05, m2Families: 0.2, m1cFamily: 3.0, rssDeltaBytes: 500000 });
/** Families the split probe loads, in load order: dev, then re, then fs. */
export const FAMILY_ORDER = Object.freeze(["dev", "re", "fs"]);
/** Loader exports the split programs call; a base without them is reported, never
 * a failure, so this probe can land before the B1 loader merges. */
export const LOADER_API = Object.freeze({ load: "loadModule", list: "loaded" });
/** Fixed in-memory stdin for M4: 200 lines, hit/miss alternating, so `grep -c hit`
 * is 100 whatever the line count. */
export const M4_INPUT = Array.from({ length: 200 }, (_, i) => (i % 2 ? "miss" : "hit")).join("\n") + "\n";
export const M4_SOURCE = "grep -c hit";
export const M4_EXPECT = "100";
/** Steady state shared with tools/measure-l2.mjs and bench/workloads.mjs: 20
 * discarded iterations, gc, then samples until BOTH 1,000 calls and 2 s. */
export const WARM_DISCARD = 20, WARM_CALLS = 1000, WARM_MS = 2000;
export const M4_ROUNDS = 9, ROUNDS = 7;
export const NOT_BUILT = "not built";

/** Families missing from `dir`; the only reason the split side reports not built. */
export function familiesMissing(dir, names = FAMILY_ORDER) {
  return names.filter((n) => !existsSync(join(dir, `${n}.wasm`)));
}

/** The reported state, so a partial measurement is never read as a full one. */
export function probeStatus({ missing = [], loader = true, error = null } = {}) {
  if (missing.length) return `${NOT_BUILT}: tmp/spike-b1/${missing.join(".wasm, ")}.wasm missing`;
  if (!loader) return "follow-up: package ships no host/core/kapi-loader.js";
  if (error) return `error: ${String(error.message ?? error).slice(0, 160)}`;
  return "measured";
}

/** `file://` URLs of the packed package entry and of the loader next to it. */
export function probeUrls(installedRoot) {
  const entry = resolveNodeEntry(JSON.parse(readFileSync(join(installedRoot, "package.json"), "utf8")));
  return { url: pathToFileURL(join(installedRoot, entry)).href,
    loader: pathToFileURL(join(installedRoot, "host", "core", "kapi-loader.js")).href };
}

/** Child preamble: the packed entry, the loader next to it, and the core instance
 * whose exports `k.*` binds to. Paths arrive in argv, so nothing is guessed. */
const preamble = (url, loader, load) => [
  "const { readFileSync } = await import(\"node:fs\");",
  "const [corePath, familyDir] = process.argv.slice(1);",
  `const { Bash } = await import(${JSON.stringify(url)});`,
  load ? `const L = await import(${JSON.stringify(loader)});` : "const L = null;",
  "const core = L ? await (await WebAssembly.instantiate(readFileSync(corePath))).instance : null;",
  "const loadFamily = async (n) => { const r = await L.loadModule(n, core.exports, core.exports.memory); if (r.error) throw new Error(n + \": \" + r.error); };",
  `const loadAll = async () => { for (const n of ${JSON.stringify(FAMILY_ORDER)}) await loadFamily(n); };`,
].join("\n");

/** M2 with the families loaded (SZ §9.2): `new Bash()` alone, then the same
 * `new Bash()` with dev, re and fs already loaded through the loader. One warm-up
 * per op, then interleaved samples, so both read the same V8 state. */
export function m2FamiliesProgram(url, loader) {
  return [
    preamble(url, loader, true),
    "const ops = { zero: () => new Bash(), families: async () => { await loadAll(); return new Bash(); } };",
    `for (const k of Object.keys(ops)) { for (let i = 0; i < ${WARM_DISCARD}; i++) await ops[k](); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = { zero: [], families: [] };",
    `for (let r = 0; r < ${ROUNDS}; r++) {`,
    "  const order = r % 2 ? [\"families\", \"zero\"] : [\"zero\", \"families\"]; // alternate, no shuffle bias",
    "  for (const k of order) { const f = performance.now(); await ops[k](); samples[k].push(performance.now() - f); }",
    "}",
    "console.log(JSON.stringify(samples));",
  ].join("\n");
}

/** M1c of a first family call (SZ §9.2): a fresh shell, gc, then the FIRST family
 * load, timed with the load included. One family, first call, nothing before it. */
export function m1cFamilyProgram(url, loader) {
  return [
    preamble(url, loader, true),
    "new Bash();",
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    `const s = performance.now(); await loadFamily(${JSON.stringify(FAMILY_ORDER[0])});`,
    "console.log(JSON.stringify(performance.now() - s));",
  ].join("\n");
}

/** One M4 sample (SZ §9.2): both engines share this isolate and the same fixed
 * in-memory input; both oracles run before either is warmed, each is warmed to
 * the 20-iteration discarded state, then one timed `grep -c` each. The RSS of
 * each engine is read after its own workload (M5 in §9.2). */
export function m4Program(splitUrl, monoUrl, loader) {
  const run = JSON.stringify(M4_SOURCE);
  const stdin = JSON.stringify(M4_INPUT);
  return [
    preamble(splitUrl, loader, true),
    `const { Bash: Mono } = await import(${JSON.stringify(monoUrl)});`,
    `const make = { split: async () => { await loadAll(); return new Bash(); }, mono: () => new Mono() };`,
    "const shell = {};",
    "for (const a of [\"split\", \"mono\"]) {",
    "  shell[a] = await make[a]();",
    `  const r = await shell[a].exec(${run}, { stdin: ${stdin} });`,
    `  if (r.exitCode !== 0 || String(r.stdout).trim() !== ${JSON.stringify(M4_EXPECT)}) throw new Error(a + " m4 oracle mismatch " + JSON.stringify(r));`,
    `  for (let i = 0; i < ${WARM_DISCARD}; i++) await shell[a].exec(${run}, { stdin: ${stdin} });`,
    "}",
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
