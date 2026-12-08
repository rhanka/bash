#!/usr/bin/env node
// SZ-0b baseline bench (SZ §8.3, §9 row SZ-0b, G-0). CI only: ours at the PR,
// ours at the base and pinned just-bash 3.6.0 run interleaved in one job.
// The runner and every judge module (speed-gate, workloads, fetch-engines) and
// pins.json come from the base commit (--base-root); the PR tree (--pr-root) is
// only data: the package under test. There is no fallback to PR judges, except
// the declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no bench/).
import { execFileSync } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, mkdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { repoRoot } from "../tools/lib.mjs";
import * as localGate from "./speed-gate.mjs";
import * as localWork from "./workloads.mjs";
import * as localFetch from "./fetch-engines.mjs";
import * as localSpike from "./spike-b1.mjs";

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

const JUDGE_FILES = ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "pins.json"];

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
    return { gate: localGate, work: localWork, fetch: localFetch, probe: localSpike, pin, bootstrap: true,
      from: `G-0 bootstrap (--allow-g0-bootstrap): base ${baseRoot} has no bench/ yet; PR judges as the declared one-time exception` };
  }
  try {
    const mods = await Promise.all(["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs"]
      .map((f) => import(pathToFileURL(join(baseRoot, "bench", f)).href)));
    const [gate, work, fetch] = mods;
    const pin = JSON.parse(readFileSync(join(baseRoot, "bench", "pins.json"), "utf8")).reference;
    return { gate, work, fetch, probe: await spikeProbe(baseRoot), pin, bootstrap: false, from: `base judges ${baseRoot}` };
  } catch (e) {
    throw new Error(`bench: base judge import failed: ${e.message}; no fallback to PR judges (SZ §8.1)`);
  }
}

/** The spike probe is no gate, so it is the one judge with a fallback: the base
 * copy when it ships bench/spike-b1.mjs, else the PR copy (a PR bench self-check
 * runs the PR's own judges and must measure the rows it adds). Null when neither
 * exists, which the runner reports as not measured. */
export async function spikeProbe(baseRoot, prRoot = repoRoot) {
  for (const root of [baseRoot, prRoot]) {
    if (existsSync(join(root, "bench", "spike-b1.mjs"))) return import(pathToFileURL(join(root, "bench", "spike-b1.mjs")).href);
  }
  return null;
}

/** G-0 baseline proposal: the measured M1c values this run publishes so the owner
 * can freeze RECORDED.M1c (OD14). Until frozen, M1c validity stays pending. */
export function g0BaselineProposal(pass) {
  const m = pass.M1c ?? {};
  return { M1c: { ref: m.ref ?? null, ours: m.ours ?? null, base: m.base ?? null },
    note: "G-0 proposal: freeze workloads RECORDED.M1c to the reference value (OD14)" };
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
  { cwd: workspace, env: childEnv(workspace), encoding: "utf8", maxBuffer: 64 << 20 });

// 3 seeds x 30 shuffled interleaved rounds per attempt (Annex H). Sample
// arrays are preallocated (90 slots per label) so the timed loop never resizes.
function measureCold(labels, work, gate, workspace) {
  const total = 90;
  const samples = Object.fromEntries(labels.map(([n]) => [n, new Array(total)]));
  const counters = Object.fromEntries(labels.map(([n]) => [n, 0]));
  for (const seed of [1, 2, 3]) {
    let s = seed;
    const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);
    for (let r = 0; r < 30; r++) {
      const order = labels.slice();
      for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }
      for (const [name, url] of order) samples[name][counters[name]++] = JSON.parse(run(work.coldProgram(url), [], workspace)).tCold;
    }
  }
  return samples;
}

// Interleaved warm measurement (SZ §8.3): M2/M3a run in one process with
// round-robin shuffled rounds (ours/base/ref alternate per round), each engine
// warmed to the steady state of tools/measure-l2.mjs (2 s and 1,000 calls, then
// GC) so RECORDED stays comparable. M1c times the FIRST exec of a fresh isolate
// per sample (see m1cSingleProgram), also round-robin shuffled. M2/M3a need
// MIN_ROUNDS rounds or more; `seed` reaches both paths so a retry differs.
export function measureWarmInterleaved(labels, work, gate, workspace, { rounds = work.MIN_ROUNDS, seed = 1, kind } = {}) {
  if (!Number.isInteger(rounds) || rounds < 1) throw new Error(`bench: rounds must be a positive integer, got ${rounds}`);
  if (kind !== "M1c" && rounds < work.MIN_ROUNDS) throw new Error(`bench: ${rounds} rounds is below the ${work.MIN_ROUNDS} Annex H minimum`);
  if (kind === "M1c") {
    const samples = Object.fromEntries(labels.map(([n]) => [n, new Array(rounds)]));
    let s = seed >>> 0;
    const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);
    for (let r = 0; r < rounds; r++) {
      const order = labels.slice();
      for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }
      for (const [name, url] of order) {
        const prog = work.m1cSingleProgram(url);
        samples[name][r] = JSON.parse(run(prog, ["--expose-gc"], workspace));
      }
    }
    return samples;
  }
  // M2/M3a: one process, round-robin interleaved; `seed` reorders the retry.
  const prog = work.warmInterleavedProgram(labels, kind, rounds, seed);
  return JSON.parse(run(prog, ["--expose-gc"], workspace));
}

const dist = (xs, gate) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });

/** Spike B1 rows (SZ §9.2 G-B1), INFO ONLY. The probe is the base judges' when they
 * ship it (a PR must not weaken its own bench) and the PR copy otherwise; a probe
 * that is absent, unbuilt or throws reports its state and returns null, so this
 * step can never fail the job and never touches `decision`. */
export async function spikeB1({ probe, prRoot, installedRoot, monoUrl, outDir, gate }) {
  if (!probe) return null;
  const corePath = join(outDir, "kernel.core.wasm");
  try {
    copyFileSync(join(installedRoot, "dist", "js", "kernel", "kernel.core.wasm"), corePath);
    return await probe.probeSplit({ root: prRoot, monoUrl, installedRoot, familyDir: join(prRoot, "tmp", "spike-b1"), corePath, gate });
  } catch (e) {
    return probe.emptyRows(probe.probeStatus({ error: e }));
  }
}

async function main(argv = process.argv.slice(2)) {
  localFetch.assertCI();
  const { baseRoot, prRoot, outDir, bootstrap } = parseBenchArgs(argv);
  mkdirSync(outDir, { recursive: true });
  mkdirSync(join(prRoot, "tmp", "bench-tmp"), { recursive: true });
  const { gate, work, fetch, probe, pin, from, bootstrap: isBootstrap } = await loadJudges(baseRoot, { bootstrap });
  const ownerNotices = [];
  // Engines live under the workspace (PR tree), not the base worktree, so base
  // staging cannot pollute the PR tree and browser-metrics finds `ours` at
  // workspace tmp/bench-engines. The consumer template comes from the base
  // judges (fetch root = baseRoot).
  const engines = join(prRoot, "tmp", "bench-engines");
  const refRoot = fetch.installReference(pin, join(engines, "ref"), baseRoot);
  const refPkg = JSON.parse(readFileSync(join(refRoot, "package.json"), "utf8"));
  if (refPkg.version !== pin.version) throw new Error(`reference ${refPkg.version} != pinned ${pin.version}`);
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
    return { installedRoot, url: pathToFileURL(assertEntryInside(installedRoot, entry)).href };
  };
  const ours = stage(prRoot, "ours");
  const oursUrl = JSON.stringify(ours.url);
  let baseUrl = null, monoUrl = null;
  try {
    const base = stage(baseRoot, "base");
    baseUrl = JSON.stringify(base.url);
    monoUrl = base.url; // G-B1: the monolith of the same commit is the base build
  } catch (e) {
    if (!isBootstrap) throw new Error(`bench: base staging failed: ${e.message}; rule (c) cannot be waived (SZ §8.3)`);
    // Fail closed under bootstrap: base stays null so a new cap breach fails
    // rather than passing as an open breach against the PR value itself.
    ownerNotices.push(`G-0 bootstrap: base staging failed (${String(e.message).slice(0, 120)}); base = null (fail closed)`);
  }
  const labels = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]].filter(([, u]) => u);
  for (const [name, url] of labels) // smoke: oracle output before anything is timed
    run(`const { Bash } = await import(${url}); const r = await new Bash().exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error(${JSON.stringify(name)} + " oracle mismatch");`, [], prRoot);
  let pass, attempt = 0;
  do {
    attempt++;
    const cold = measureCold(labels, work, gate, prRoot);
    // Interleaved warm sampling: one sample per engine per shuffled round, at
    // least work.MIN_ROUNDS timed rounds per metric (Annex H).
    const m2Samples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: work.MIN_ROUNDS, seed: 11 + attempt, kind: "M2" });
    const m3aSamples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: work.MIN_ROUNDS, seed: 21 + attempt, kind: "M3a" });
    // M1c is one fresh process per sample, so its default sample count is
    // M1C_SAMPLES (100: the tool/measure-l2 fresh-first-exec protocol) rather
    // than the Annex H round minimum, which applies to the in-isolate rounds.
    const m1cSamples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: work.M1C_SAMPLES, seed: 31 + attempt, kind: "M1c" });
    const byName = {};
    for (const name of labels.map(([n]) => n)) {
      byName[name] = { M2: dist(m2Samples[name], gate), M3a: dist(m3aSamples[name], gate) };
    }
    const m1c = Object.fromEntries(Object.entries(m1cSamples).map(([k, v]) => [k, dist(v, gate)]));
    const C = Object.fromEntries(Object.entries(cold).map(([k, v]) => [k, dist(v, gate)]));
    // Missing base fails closed as null (never the PR value).
    const withBase = (cur) => ({ base: cur?.median ?? null, baseP95: cur?.p95 ?? null });
    pass = {
      M1: { ours: C.ours.median, ref: C.ref.median, ...withBase(C.base) },
      M2: { ours: byName.ours.M2.median, ref: byName.ref.M2.median, ...withBase(byName.base?.M2) },
      M3a: { ours: byName.ours.M3a.median, ref: byName.ref.M3a.median, ...withBase(byName.base?.M3a) },
      M1c: { ours: m1c.ours.median, ref: m1c.ref.median, ...withBase(m1c.base) },
      M2_fam2: { ours: null }, M1b: { ours: null }, M1d: { ours: null },
    };
    pass.decision = gate.decideSpeed(pass, { ...work.METRICS, M2_fam2: {} }, work.OPEN_BREACH_CEILING);
    Object.assign(pass.decision.metrics, {
      M2_fam2: { verdict: "na", reason: "no families before B1; harness records zero-family M2 only" },
      M1b: { verdict: "follow-up", reason: "browser harness: bench/browser-metrics.mjs" },
      M1d: { verdict: "follow-up", reason: "monolith extra fetch is zero; split fetch from G-B1" },
    });
  } while (pass.decision.verdict === "void" && attempt < 3);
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
  const spike = await spikeB1({ probe, prRoot, installedRoot: ours.installedRoot, monoUrl, outDir, gate });
  const result = {
    version: 1, slice: "SZ-0b", judgesFrom: from, attempt, verdict: pass.decision.verdict,
    baseSha: (process.env.GITHUB_BASE_SHA ?? "").trim() || null, commit: process.env.GITHUB_SHA ?? null,
    metrics: pass, decision: pass.decision, baseline: g0BaselineProposal(pass),
    // INFO ONLY (SZ §9.2 G-B1): its own key, never inside `metrics` or `decision`.
    spikeB1: spike,
    sizes: {
      totalRaw: sizes.raw, totalGzip: sizes.gzip, files: sizes.files.length,
      browserEntry: browserSizes.entry,
    },
    openBreaches: pass.decision.openBreaches,
    ownerNotices, names: Object.fromEntries(Object.entries(names).map(([k, v]) => [k, { via: v.via, count: v.names?.length ?? null, note: v.note ?? null }])),
    commandNames: names,
  };
  writeFileSync(join(outDir, "results.json"), JSON.stringify(result, null, 2) + "\n");
  // The spike rows are appended after the gating summary and never enter it.
  const md = [renderMarkdown(result, work), spike ? probe.renderSpike(spike) : ""].filter(Boolean).join("\n");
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
      `- ${b.metric}: ours ${fmt(b.ours)} vs base ${fmt(b.base)}, ref ${fmt(b.ref)}, ratio to just-bash ${b.ratio?.toFixed(3)} (cap ${b.ratioCap}), absolute target ${b.absolute ?? "set at G-0"}, ceiling ${b.ceiling === undefined || b.ceiling === null ? "unpinned (OD15)" : fmt(b.ceiling)}`)];
  return ["## SZ-0b speed baseline (G-0)", ``,
    `Judges: ${r.judgesFrom}. Attempts: ${r.attempt}. Verdict: **${r.verdict}**.`,
    `G-0 baseline proposal (freeze RECORDED.M1c at OD14): M1c reference ${fmt(bl.ref)} ms, ours ${fmt(bl.ours)} ms, base ${fmt(bl.base)} ms.`,
    "M2 covers zero loaded families; two-family M2, M1b and M1d are follow-up/provisional (OD14 freezes M1b/M1d at G-0).", ``,
    "| Metric | Ours (PR) | Base | Reference | Ratio PR/ref | Absolute target | Verdict |",
    "|---|---|---|---|---|---|---|",
    ...["M1", "M2", "M3a", "M1c"].map(row),
    "| M2 (2 families) | n/a | n/a | n/a | — | 0.20 ms | na |",
    "| M1b | follow-up | follow-up | follow-up | provisional 0.50x | set at G-0 | follow-up |",
    "| M1d | follow-up | follow-up | follow-up | provisional 0.50x | set at G-0 | follow-up |", ``,
    ...openLines, ``,
    `Reference just-bash@3.6.0: ${r.sizes.files} shipped files, total JS ${r.sizes.totalRaw} B raw / ${r.sizes.totalGzip} B gzip; browser entry ${r.sizes.browserEntry ?? "?"} (from package.json metadata only).`,
    `Command names: ours via ${r.names.ours?.via ?? "?"} (${r.names.ours?.count ?? "?"}), ref via ${r.names.ref?.via ?? "?"} (${r.names.ref?.count ?? "?"}).`,
    ...r.ownerNotices.map((n) => `Owner notice: ${n}`)].join("\n");
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main().catch((e) => { console.error(`bench failed: ${e.message}`); process.exit(1); });
