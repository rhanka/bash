#!/usr/bin/env node
// SZ-0b baseline bench (SZ §8.3, §9 row SZ-0b, G-0). CI only: ours at the PR,
// ours at the base and pinned just-bash 3.6.0 run interleaved in one job.
// The runner and every judge module (speed-gate, workloads, fetch-engines) and
// pins.json come from the base commit (--base-root); the PR tree (--pr-root) is
// only data: the package under test. There is no fallback to PR judges, except
// the declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no bench/).
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { repoRoot } from "../tools/lib.mjs";
import * as localGate from "./speed-gate.mjs";
import * as localWork from "./workloads.mjs";
import * as localFetch from "./fetch-engines.mjs";

/** Parsed CLI. --base-root is required: without the base tree nothing is judgeable,
 * and judging the PR with PR modules would let a PR weaken its own gate.
 * BENCH_ARGS is validated: only the four known flags are accepted. */
export function parseBenchArgs(argv) {
  const allowed = new Set(["--base-root", "--pr-root", "--out", "--allow-g0-bootstrap"]);
  for (const a of argv) if (a.startsWith("--") && !allowed.has(a)) throw new Error(`bench: unknown argument ${a} (allowed: ${[...allowed].join(", ")})`);
  if (argv.includes("--allow-g0-bootstrap") && argv.indexOf("--allow-g0-bootstrap") !== argv.lastIndexOf("--allow-g0-bootstrap")) throw new Error("bench: duplicate --allow-g0-bootstrap");
  if (argv.includes("--base-root") && argv.indexOf("--base-root") === argv.length - 1) throw new Error("bench: --base-root requires a value");
  if (argv.includes("--pr-root") && argv.indexOf("--pr-root") === argv.length - 1) throw new Error("bench: --pr-root requires a value");
  if (argv.includes("--out") && argv.indexOf("--out") === argv.length - 1) throw new Error("bench: --out requires a value");
  const at = (v) => (v === null || v === undefined || v === "" ? null : v);
  const opt = (n) => at(argv.includes(n) ? argv[argv.indexOf(n) + 1] : null);
  const base = opt("--base-root"), pr = opt("--pr-root"), out = opt("--out");
  if (!base) throw new Error("bench: missing --base-root (base worktree); refusing to judge the PR with PR judges (SZ §8.1)");
  const prRoot = pr ? resolve(pr) : repoRoot;
  return { baseRoot: resolve(base), prRoot, outDir: resolve(out ?? join(prRoot, "tmp", "bench-results")), bootstrap: argv.includes("--allow-g0-bootstrap") };
}

const JUDGE_FILES = ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "pins.json"];

/** Base-commit judges (SZ §8.1). Throws when the base root or any judge module is
 * missing, or when a judge fails to import: a PR must never fall back to judging
 * itself. The declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no
 * bench/ yet) is the only exception, and it is impossible once the base has bench/.
 * Bootstrap is refused whenever ANY base judge file exists (not only when all do). */
export async function loadJudges(baseRoot, { bootstrap = false } = {}) {
  if (!existsSync(baseRoot)) throw new Error(`bench: base root ${baseRoot} is missing; no fallback to PR judges (SZ §8.1)`);
  const missing = JUDGE_FILES.filter((f) => !existsSync(join(baseRoot, "bench", f)));
  if (bootstrap && missing.length < JUDGE_FILES.length) {
    throw new Error(`bench: --allow-g0-bootstrap refused: base ${baseRoot} already has bench/${JUDGE_FILES[0]} (bootstrap is one-time; run base judges) (SZ §8.1)`);
  }
  if (missing.length && !bootstrap) {
    throw new Error(`bench: base judges missing (${missing.join(", ")}); declare the one-time G-0 bootstrap or run base judges (SZ §8.1)`);
  }
  if (missing.length) {
    const pin = JSON.parse(readFileSync(join(repoRoot, "bench", "pins.json"), "utf8")).reference;
    return { gate: localGate, work: localWork, fetch: localFetch, pin, bootstrap: true,
      from: `G-0 bootstrap (--allow-g0-bootstrap): base ${baseRoot} has no bench/ yet; PR judges as the declared one-time exception` };
  }
  try {
    const [gate, work, fetch] = await Promise.all(
      ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs"].map((f) => import(pathToFileURL(join(baseRoot, "bench", f)).href)));
    const pin = JSON.parse(readFileSync(join(baseRoot, "bench", "pins.json"), "utf8")).reference;
    return { gate, work, fetch, pin, bootstrap: false, from: `base judges ${baseRoot}` };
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

/** Entry containment: the resolved package entry must stay inside installedRoot
 * (realpath prefix check), else fail. A PR setting exports["."] or main to a
 * ../ path escaping the staged package must not benchmark unpacked PR files. */
export function assertEntryInside(installedRoot, entry) {
  const abs = resolve(installedRoot, entry);
  const realRoot = realpathSync(installedRoot);
  let realEntry;
  try { realEntry = realpathSync(abs); } catch { realEntry = resolve(abs); }
  if (!(realEntry === realRoot || realEntry.startsWith(realRoot + "/"))) {
    throw new Error(`bench: package entry ${entry} escapes installed root ${installedRoot}`);
  }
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
// round-robin shuffled rounds (ours/base/ref alternate per round; 20 warmups +
// GC before timing) so RECORDED stays comparable and the 0.6x–1.25x validity
// band stays meaningful. M1c uses a fresh isolate per sample (GC before
// timing; module/Wasm load timed every sample), also round-robin shuffled.
export function measureWarmInterleaved(labels, work, gate, workspace, { rounds = 90, seed = 1, kind } = {}) {
  if (kind === "M1c") {
    const samples = Object.fromEntries(labels.map(([n]) => [n, new Array(rounds)]));
    let s = seed;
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
  // M2/M3a: one process, round-robin interleaved.
  const prog = work.warmInterleavedProgram(labels, kind, rounds);
  return JSON.parse(run(prog, ["--expose-gc"], workspace));
}

const dist = (xs, gate) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });

async function main(argv = process.argv.slice(2)) {
  localFetch.assertCI();
  const { baseRoot, prRoot, outDir, bootstrap } = parseBenchArgs(argv);
  mkdirSync(outDir, { recursive: true });
  mkdirSync(join(prRoot, "tmp", "bench-tmp"), { recursive: true });
  const { gate, work, fetch, pin, from, bootstrap: isBootstrap } = await loadJudges(baseRoot, { bootstrap });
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
  assertEntryInside(refRoot, refEntry);
  const refUrl = JSON.stringify(pathToFileURL(join(refRoot, refEntry)).href);
  // Package entry resolved through `exports` (resolveNodeEntry), not a
  // hardcoded dist/js/index.js, so the timed entry cannot diverge from metadata.
  // Entry containment is enforced: the resolved entry must stay inside the
  // staged package root (realpath prefix check), else fail.
  const stage = (src, tag) => {
    const pkg = JSON.parse(readFileSync(join(src, "package.json"), "utf8"));
    const entry = fetch.resolveNodeEntry(pkg);
    if (!entry) throw new Error(`${src}/package.json names no node entry`);
    const installedRoot = fetch.installOurs(src, join(engines, tag), prRoot);
    assertEntryInside(installedRoot, entry);
    return pathToFileURL(join(installedRoot, entry)).href;
  };
  const oursUrl = JSON.stringify(stage(prRoot, "ours"));
  let baseUrl = null;
  try {
    baseUrl = JSON.stringify(stage(baseRoot, "base"));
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
    // Interleaved warm sampling: one sample per engine per shuffled round.
    const m2Samples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: 90, seed: 11 + attempt, kind: "M2" });
    const m3aSamples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: 90, seed: 21 + attempt, kind: "M3a" });
    const m1cSamples = measureWarmInterleaved(labels, work, gate, prRoot, { rounds: 90, seed: 31 + attempt, kind: "M1c" });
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
    pass.decision = gate.decideSpeed(pass, { ...work.METRICS, M2_fam2: {} });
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
  const result = {
    version: 1, slice: "SZ-0b", judgesFrom: from, attempt, verdict: pass.decision.verdict,
    baseSha: (process.env.GITHUB_BASE_SHA ?? "").trim() || null, commit: process.env.GITHUB_SHA ?? null,
    metrics: pass, decision: pass.decision, baseline: g0BaselineProposal(pass),
    sizes: {
      totalRaw: sizes.raw, totalGzip: sizes.gzip, files: sizes.files.length,
      browserEntry: browserSizes.entry,
    },
    openBreaches: pass.decision.openBreaches,
    ownerNotices, names: Object.fromEntries(Object.entries(names).map(([k, v]) => [k, { via: v.via, count: v.names?.length ?? null, note: v.note ?? null }])),
    commandNames: names,
  };
  writeFileSync(join(outDir, "results.json"), JSON.stringify(result, null, 2) + "\n");
  const md = renderMarkdown(result, work);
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
      `- ${b.metric}: ours ${fmt(b.ours)} vs base ${fmt(b.base)}, ref ${fmt(b.ref)}, ratio to just-bash ${b.ratio?.toFixed(3)} (cap ${b.ratioCap}), absolute target ${b.absolute ?? "set at G-0"}`)];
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
