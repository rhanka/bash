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
  if (!loader) return "follow-up: package ships no host/node/kapi-loader.js";
  // A child failure carries the command line in its message: report the stderr tail instead.
  if (error) return `error: ${String(error.stderr?.toString().trim() || error.message || error).slice(-300)}`;
  return "measured";
}

/** `file://` URLs of the packed package entry and of the spike loader. The package ships
 * no host/ tree, so the loader comes from the PR tree that built the families. */
export function probeUrls(installedRoot, root = installedRoot) {
  const entry = resolveNodeEntry(JSON.parse(readFileSync(join(installedRoot, "package.json"), "utf8")));
  return { url: pathToFileURL(join(installedRoot, entry)).href,
    loader: pathToFileURL(join(root, "host", "node", "kapi-loader.js")).href };
}

/** Child preamble: the packed entry, the loader next to it, and the core instance
 * whose exports `k.*` binds to. Paths arrive in argv, so nothing is guessed. */
const preamble = (url, loader, load) => [
  "const { readFileSync } = await import(\"node:fs\");",
  "const [corePath, familyDir] = process.argv.slice(1);",
  `const { Bash } = await import(${JSON.stringify(url)});`,
  load ? `const L = await import(${JSON.stringify(loader)});` : "const L = null;",
  // The core's component-model imports are stubbed (resource handles only): the families bind to
  // its k.* exports and its memory, never to the resource glue.
  "const coreMod = L ? new WebAssembly.Module(readFileSync(corePath)) : null;",
  "const stubs = {}; if (coreMod) for (const i of WebAssembly.Module.imports(coreMod)) { if (i.kind === \"function\") (stubs[i.module] ??= {})[i.name] = () => 0; }",
  "const core = coreMod ? await WebAssembly.instantiate(coreMod, stubs) : null;",
  // The family directory arrives in argv (the PR tree's tmp/spike-b1, set by
  // spikeB1 in run.mjs): it is never derived from this bench copy's location,
  // so a bench candidate copied elsewhere still loads the PR families.
  "const loadFamily = async (n) => { const r = await L.loadModule(n, core.exports, core.exports.memory, { root: familyDir }); if (r.error) throw new Error(n + \": \" + r.error); };",
  `const loadAll = async () => { for (const n of ${JSON.stringify(FAMILY_ORDER)}) await loadFamily(n); };`,
].join("\n");

/** M2 with the families loaded (SZ §9.2): `new Bash()` alone, then the same
 * `new Bash()` with dev, re and fs already loaded through the loader. One warm-up
 * per op, then interleaved samples, so both read the same V8 state. */
export function m2FamiliesProgram(url, loader) {
  return [
    preamble(url, loader, Boolean(loader)),
    // Without a loader only the zero-family row exists: never import a null URL.
    loader ? "const ops = { zero: () => new Bash(), families: async () => { await loadAll(); return new Bash(); } };" : "const ops = { zero: () => new Bash() };",
    `for (const k of Object.keys(ops)) { for (let i = 0; i < ${WARM_DISCARD}; i++) await ops[k](); }`,
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const samples = Object.fromEntries(Object.keys(ops).map((k) => [k, []]));",
    `for (let r = 0; r < ${ROUNDS}; r++) {`,
    "  const keys = Object.keys(ops); const order = r % 2 ? [...keys].reverse() : keys; // alternate, no shuffle bias",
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

/** Child lines that build the split shell: the PR-tree Node entry (which wires the family loader),
 * a shell that asked for the `re` family into its own instance. `familyDir` arrives in argv. */
const splitShellLines = (loader) => [
  `const loaderUrl = new URL(${JSON.stringify(loader)});`,
  "const hostDir = new URL(\"..\", new URL(\".\", loaderUrl));",
  // Assembled from the PR-tree modules (as the dispatch tests do): the shipped Node entry reaches the
  // family loader through a bundled adapter file that only exists in the packed tree.
  "const { createFacade } = await import(new URL(\"core/facade.js\", hostDir));",
  "const { nodeLoader } = await import(new URL(\"node/load.js\", hostDir));",
  "const { familyLoader } = await import(new URL(\"node/kapi-loader.js\", hostDir));",
  "const { Bash: Split } = createFacade(nodeLoader, { browser: false, loadFamily: familyLoader });",
  "await Split.precompile();",
  "const { INTERNAL } = await import(new URL(\"core/instance.js\", hostDir));",
  "const splitShell = () => new Split({ [INTERNAL]: { families: [\"re\"], familyFiles: { re: familyDir + \"/re.wasm\" } } });",
];

/** One M4 sample (SZ §9.2): both engines share this isolate and the same fixed
 * in-memory input; the split shell is the same build with the `re` family loaded into its own
 * instance, the monolith shell the same build with no family. Both oracles run before either is
 * warmed, each is warmed to the 20-iteration discarded state, then timed `grep -c` pairs run
 * interleaved with alternating order (several per process). The family's own counter, read through
 * the loader, proves the split shell called it (`splitRuns`); without that proof no dispatch is
 * claimed. RSS is read after each engine's workload (M5 in §9.2). */
export function m4Program(splitUrl, monoUrl, loader, refUrl = null) {
  const run = JSON.stringify(M4_SOURCE);
  const stdin = JSON.stringify(M4_INPUT);
  const refLines = refUrl ? [
    // The reference engine (just-bash, through the same bench plumbing as the M1/M2/M3a
    // rows) runs the identical workload in this isolate. It is info only: any ref failure
    // (import, oracle, exec) drops ref samples to null and never disturbs split/mono.
    "let refOk = false;",
    "try {",
    `  const { Bash: RefBash } = await import(${JSON.stringify(refUrl)});`,
    "  shell.ref = new RefBash();",
    `  const rr = await shell.ref.exec(${run}, { stdin: ${stdin} });`,
    `  if (rr.exitCode !== 0 || String(rr.stdout).trim() !== ${JSON.stringify(M4_EXPECT)}) throw new Error("ref m4 oracle mismatch " + JSON.stringify(rr));`,
    `  for (let i = 0; i < ${WARM_DISCARD}; i++) await shell.ref.exec(${run}, { stdin: ${stdin} });`,
    "  refOk = true;",
    "} catch { refOk = false; }",
  ] : [];
  return [
    preamble(splitUrl, loader, true),
    ...splitShellLines(loader),
    `const { Bash: Mono } = await import(${JSON.stringify(monoUrl)});`,
    "const shell = { split: splitShell(), mono: new Mono() };",
    "for (const a of [\"split\", \"mono\"]) {",
    `  const r = await shell[a].exec(${run}, { stdin: ${stdin} });`,
    `  if (r.exitCode !== 0 || String(r.stdout).trim() !== ${JSON.stringify(M4_EXPECT)}) throw new Error(a + " m4 oracle mismatch " + JSON.stringify(r));`,
    `  for (let i = 0; i < ${WARM_DISCARD}; i++) await shell[a].exec(${run}, { stdin: ${stdin} });`,
    "}",
    ...refLines,
    "const fam = typeof L.peekFamily === \"function\" ? L.peekFamily(\"re\") : null;",
    "const splitRuns = fam && typeof fam.counter === \"function\" ? fam.counter(0, 0, 0) : 0;",
    "if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }",
    "const names = (typeof refOk !== \"undefined\" && refOk) ? Object.keys(shell) : [\"split\", \"mono\"];",

    "const pairs = { split: [], mono: [], ref: [] }; const rss = {};",
    "for (let r = 0; r < 3; r++) {",
    "  const off = r % names.length; const order = names.map((_, i) => names[(i + off) % names.length]);",
    "  for (const a of order) {",
    `    try { const f = performance.now(); await shell[a].exec(${run}, { stdin: ${stdin} }); pairs[a].push(performance.now() - f); } catch (e) { if (a !== \"ref\") throw e; }`,
    "    rss[a] = process.memoryUsage().rss;",
    "  }",
    "}",
    "const med = (xs) => [...xs].sort((x, y) => x - y)[Math.floor(xs.length / 2)];",
    "const at = { split: med(pairs.split), mono: med(pairs.mono), ref: pairs.ref.length ? med(pairs.ref) : null, splitRss: rss.split, monoRss: rss.mono, splitRuns };",
    "console.log(JSON.stringify(at));",
  ].join("\n");
}

const childEnv = (root) => ({ ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: join(root, "tmp", "bench-tmp") });

/** One isolate per sample: --expose-gc, argv carries the core and family paths, cwd
 * is the PR tree so any tmp/ write stays in the worktree. */
export function sample({ root, corePath, familyDir }, source) {
  return JSON.parse(execFileSync(process.execPath, ["--expose-gc", "--input-type=module", "--eval", source, corePath, familyDir],
    { cwd: root, env: childEnv(root), encoding: "utf8", maxBuffer: 8 << 20 }));
}

/** The loader is importable from the packed tree and exports the two APIs the
 * programs call; anything else is a declared state, not an error. */
export function loaderState(loader, mod) {
  const ok = typeof mod?.[LOADER_API.load] === "function" && typeof mod?.[LOADER_API.list] === "function";
  // A valid loader carries no reason: probeStatus reports any reason as an error.
  return { ok, reason: ok ? null : `${loader} exports no ${LOADER_API.load}()/${LOADER_API.list}()` };
}

/** A record with no measurement at all: the state alone, for a split step that
 * threw or a family tree that was never built. */
export function emptyRows(status) {
  return { status, gating: false, gate: { ...GATE }, families: FAMILY_ORDER, RSS: { split: null, mono: null, delta: null, target: `<= monolith + ${GATE.rssDeltaBytes / 1000} KB` } };
}

/** Monolith rows alone (not built, or a split step that threw): the zero-family
 * M2 reference and the reported state, so a failed split row still says what it
 * failed on. Also info only. */
export function monoRows({ root, monoUrl, corePath, familyDir = join(root, "tmp", "spike-b1"), gate, load = sample, error = null }) {
  const rows = emptyRows(probeStatus({ missing: familiesMissing(familyDir), error }));
  try {
    const m2 = load({ root, corePath, familyDir }, m2FamiliesProgram(monoUrl, null));
    rows.M2 = { zero: gate.median(m2.zero), families: null, delta: null, target: `<= ${GATE.m2Families} ms with the families loaded` };
  } catch (e) { rows.M2 = { zero: null, families: null, delta: null, error: String(e.message).slice(0, 120) }; }
  return rows;
}

/** Spike B1 rows, INFO ONLY: never a verdict, never a job status. Each split row
 * is a split/monolith comparison on the same commit, so a ratio (or a delta for
 * the additive costs) is the only thing reported. A missing family or loader
 * reports its state and measures the monolith alone where that still means
 * something (M2) rather than inventing a split value. */
export async function probeSplit({ root, monoUrl, refUrl = null, ref = null, installedRoot, familyDir, corePath, gate, load = sample }) {
  const refEntry = refUrl ?? ref;
  const rows = { status: "measured", gating: false, gate: { ...GATE }, families: FAMILY_ORDER };
  const missing = familiesMissing(familyDir);
  if (missing.length) return monoRows({ root, monoUrl, corePath, familyDir, gate, load });
  const { url, loader } = probeUrls(installedRoot, root);
  const state = await import(loader).then((mod) => loaderState(loader, mod), (e) => ({ ok: false, reason: e.message }));
  // The core the families bind to is the packed one, staged out of the engine tree.
  const split = state.ok;
  rows.status = probeStatus({ loader: split, error: state.reason });
  const fail = (e) => { rows.status = probeStatus({ loader: true, error: e }); };
  const once = (src) => load({ root, corePath, familyDir }, src);
  // M2: `new Bash()` with dev, re and fs loaded, against `new Bash()` alone.
  try {
    const m2 = once(m2FamiliesProgram(split ? url : monoUrl, loader));
    rows.M2 = { zero: gate.median(m2.zero), families: split ? gate.median(m2.families) : null };
    rows.M2.delta = split ? rows.M2.families - rows.M2.zero : null;
    rows.M2.target = `<= ${GATE.m2Families} ms with the families loaded`;
  } catch (e) { fail(e); }
  // M4 and RSS: one loop, both engines per sample, oracles checked in the child.
  // The reference column (just-bash through refEntry) rides in the same child and is
  // info only: missing or failed ref samples read as null, never as a split failure.
  if (split) {
    try {
      const at = []; for (let i = 0; i < M4_ROUNDS; i++) at.push(once(m4Program(url, monoUrl, loader, refEntry)));
      const s = gate.median(at.map((x) => x.split)), mo = gate.median(at.map((x) => x.mono));
      const refs = at.map((x) => x.ref).filter((v) => typeof v === "number" && Number.isFinite(v));
      const refMedian = refs.length ? gate.median(refs) : null;
      // Dispatch is claimed only when every sample's oracle proves the split shell called the family.
      const proved = at.every((x) => (x.splitRuns ?? 0) > 0);
      SHELL_DISPATCH = proved;
      rows.M4 = { split: s, mono: mo, ref: refMedian, ratio: s / mo, refRatio: refMedian ? s / refMedian : null, dispatch: proved, target: `<= ${GATE.m4}x (split/monolith)` };
      rows.RSS = { split: gate.median(at.map((x) => x.splitRss)), mono: gate.median(at.map((x) => x.monoRss)) };
    } catch (e) { fail(e); }
  }
  // M1c: first family call of a fresh shell, the family load inside the timer.
  if (split) {
    try {
      const xs = []; for (let i = 0; i < ROUNDS; i++) xs.push(once(m1cFamilyProgram(url, loader)));
      rows.M1c = { family: gate.median(xs), target: `<= ${GATE.m1cFamily} ms, load included` };
    } catch (e) { fail(e); }
  }
  if (!rows.RSS) rows.RSS = { split: null, mono: null };
  rows.RSS.delta = rows.RSS.split === null || rows.RSS.mono === null ? null : rows.RSS.split - rows.RSS.mono;
  return commit(rows);
}

/** Every record carries the RSS target text, so a null prints as its state and
 * never as a hint that the row passed. */
function commit(rows) {
  rows.RSS.target = `<= monolith + ${GATE.rssDeltaBytes / 1000} KB`;
  return rows;
}

/** Shell dispatch (spike B1): the kernel calls a loaded family's entry through its exported table
 * (`family_take` records the index, `kdispatch::run_re` calls it, `k_family_runs` counts the calls).
 * This flag starts false and `probeSplit` sets it only when the M4 children's oracle (the family's
 * own counter) proves every split sample ran the family; until then M4 reads as not comparable. */
export let SHELL_DISPATCH = false;

/** The summary section: INFO ONLY, appended after the gating table. A null prints
 * as n/a, so an unbuilt spike reads as unbuilt and never as a pass. */
export function renderSpike(rows) {
  const n = (x, d = 3) => (x === null || x === undefined ? "n/a" : x.toFixed(d));
  const kb = (x) => (x === null || x === undefined ? "n/a" : `${Math.round(x / 1024)} KB`);
  const m = rows.M4, m2 = rows.M2, m1c = rows.M1c, r = rows.RSS;
  const refRatio = m?.refRatio ?? (m?.ref && m?.split ? m.split / m.ref : null);
  const refText = m?.ref === null || m?.ref === undefined ? "ref n/a ms" : `ref ${n(m.ref)} ms, split/ref ${n(refRatio)}x`;
  return ["", "## Spike B1 (info only)", "",
    `Status: ${rows.status}. Gating: no, this section never changes the verdict. Families: ${rows.families.join(", ")}.`, "",
    "| Row | Criterion | Measured | Target |", "|---|---|---|---|",
    `| M4 | \`grep -c\` over one fixed in-memory input, split against monolith | ${!(SHELL_DISPATCH && m?.dispatch) ? `not comparable: no proven shell dispatch (PR ${n(m?.split)} ms, base ${n(m?.mono)} ms, ref ${n(m?.ref)} ms)` : m ? `${n(m.ratio)}x (split ${n(m.split)} ms, mono ${n(m.mono)} ms, ${refText})` : "n/a"} | <= ${GATE.m4}x |`,
    `| M2 | \`new Bash()\` with dev, re and fs loaded | ${m2?.families === null || m2?.families === undefined ? "n/a" : `${n(m2.families, 4)} ms (zero-family ${n(m2.zero, 4)} ms, delta ${n(m2.delta, 4)} ms)`} | <= ${GATE.m2Families} ms |`,
    `| M1c | first family call of a fresh shell, load included | ${m1c ? `${n(m1c.family)} ms${SHELL_DISPATCH ? "" : " (family load into a standalone core, not a shell call)"}` : "n/a"} | <= ${GATE.m1cFamily} ms |`,
    `| RSS | \`process.memoryUsage().rss\`, split against monolith | ${r?.delta === null || r?.delta === undefined ? `n/a (monolith ${kb(r?.mono)})` : `${kb(r.delta)} (split ${kb(r.split)}, monolith ${kb(r.mono)})`} | <= monolith + ${GATE.rssDeltaBytes / 1000} KB |`];
}
