#!/usr/bin/env node
// SZ-0b baseline bench (SZ §8.3, §9 row SZ-0b, G-0). CI only: ours at the PR,
// ours at the base and pinned just-bash 3.6.0 run interleaved in one job.
// The runner and every judge module (speed-gate, workloads, fetch-engines) and
// pins.json come from the base commit (--base-root); the PR tree (--pr-root) is
// only data: the package under test. There is no fallback to PR judges, except
// the declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no bench/).
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { repoRoot } from "../tools/lib.mjs";
import * as localGate from "./speed-gate.mjs";
import * as localWork from "./workloads.mjs";
import * as localFetch from "./fetch-engines.mjs";

/** Parsed CLI. --base-root is required: without the base tree nothing is judgeable,
 * and judging the PR with PR modules would let a PR weaken its own gate. */
export function parseBenchArgs(argv) {
  const at = (v) => (v === null || v === undefined || v === "" ? null : v);
  const opt = (n) => at(argv.includes(n) ? argv[argv.indexOf(n) + 1] : null);
  const base = opt("--base-root"), pr = opt("--pr-root"), out = opt("--out");
  if (!base) throw new Error("bench: missing --base-root (base worktree); refusing to judge the PR with PR judges (SZ §8.1)");
  return { baseRoot: resolve(base), prRoot: pr ? resolve(pr) : repoRoot, outDir: resolve(out ?? join(repoRoot, "tmp", "bench-results")), bootstrap: argv.includes("--allow-g0-bootstrap") };
}

const JUDGE_FILES = ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "pins.json"];

/** Base-commit judges (SZ §8.1). Throws when the base root or any judge module is
 * missing, or when a judge fails to import: a PR must never fall back to judging
 * itself. The declared one-time G-0 bootstrap (--allow-g0-bootstrap, base has no
 * bench/ yet) is the only exception. */
export async function loadJudges(baseRoot, { bootstrap = false } = {}) {
  if (!existsSync(baseRoot)) throw new Error(`bench: base root ${baseRoot} is missing; no fallback to PR judges (SZ §8.1)`);
  const missing = JUDGE_FILES.filter((f) => !existsSync(join(baseRoot, "bench", f)));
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

const childEnv = () => ({ ...process.env, LC_ALL: "C", TZ: "UTC", TMPDIR: join(repoRoot, "tmp", "bench-tmp") });
const run = (src, flags = []) => execFileSync(process.execPath, [...flags, "--input-type=module", "--eval", src],
  { cwd: repoRoot, env: childEnv(), encoding: "utf8", maxBuffer: 64 << 20 });

// 3 seeds x 30 shuffled interleaved rounds per attempt (Annex H).
function measureCold(labels, work, gate) {
  const samples = Object.fromEntries(labels.map(([n]) => [n, []]));
  for (const seed of [1, 2, 3]) {
    let s = seed;
    const next = () => (s = (Math.imul(1664525, s) + 1013904223) >>> 0);
    for (let r = 0; r < 30; r++) {
      const order = labels.slice();
      for (let i = order.length - 1; i > 0; i--) { const j = next() % (i + 1); [order[i], order[j]] = [order[j], order[i]]; }
      for (const [name, url] of order) samples[name].push(JSON.parse(run(work.coldProgram(url))).tCold);
    }
  }
  return samples;
}

const dist = (xs, gate) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });

async function main(argv = process.argv.slice(2)) {
  localFetch.assertCI();
  const { baseRoot, prRoot, outDir, bootstrap } = parseBenchArgs(argv);
  mkdirSync(outDir, { recursive: true });
  mkdirSync(join(repoRoot, "tmp", "bench-tmp"), { recursive: true });
  const { gate, work, fetch, pin, from, bootstrap: isBootstrap } = await loadJudges(baseRoot, { bootstrap });
  const ownerNotices = [];
  const engines = join(repoRoot, "tmp", "bench-engines");
  const refRoot = fetch.installReference(pin, join(engines, "ref"), repoRoot, { resultsDir: outDir });
  if (existsSync(join(outDir, "ref-consumer-package-lock.json")))
    ownerNotices.push("first-run reference lockfile generated (no network here to pin it); commit tmp/bench-results/ref-consumer-package-lock.json to bench/ref-consumer/package-lock.json as a follow-up");
  const refPkg = JSON.parse(readFileSync(join(refRoot, "package.json"), "utf8"));
  if (refPkg.version !== pin.version) throw new Error(`reference ${refPkg.version} != pinned ${pin.version}`);
  const refEntry = fetch.resolveNodeEntry(refPkg);
  if (!refEntry) throw new Error("reference package.json names no node entry");
  const refUrl = JSON.stringify(pathToFileURL(join(refRoot, refEntry)).href);
  const stage = (src, tag) => pathToFileURL(join(fetch.installOurs(src, join(engines, tag)), "dist", "js", "index.js")).href;
  const oursUrl = JSON.stringify(stage(prRoot, "ours"));
  let baseUrl = null;
  try {
    baseUrl = JSON.stringify(stage(baseRoot, "base"));
  } catch (e) {
    if (!isBootstrap) throw new Error(`bench: base staging failed: ${e.message}; rule (c) cannot be waived (SZ §8.3)`);
    ownerNotices.push(`G-0 bootstrap: base staging failed (${String(e.message).slice(0, 120)}); base values reuse the PR run for rule (c) as the declared one-time exception`);
  }
  // SZ-A9: snapshot-less variant (OD12) — built once under tmp/no-snapshot/ when
  // the base judges know work.SNAPSHOT, otherwise best-effort and never gating.
  const snapshotPlainUrl = (() => {
    try {
      const entry = join(repoRoot, "tmp", "no-snapshot", "js", "index.js");
      if (!existsSync(entry)) {
        execFileSync("node", [join(repoRoot, "tools", "build.mjs")],
          { cwd: repoRoot, env: { ...process.env, SZ_NO_SNAPSHOT: "1", LC_ALL: "C", TZ: "UTC", TMPDIR: join(repoRoot, "tmp", "bench-tmp") } });
      }
      if (!existsSync(entry)) return null;
      return JSON.stringify(pathToFileURL(entry).href);
    } catch { return null; }
  })();
  const labels = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]].filter(([, u]) => u);
  for (const [name, url] of labels) // smoke: oracle output before anything is timed
    run(`const { Bash } = await import(${url}); const r = await new Bash().exec("echo hi"); if (r.stdout !== "hi\\n" || r.exitCode !== 0) throw new Error(${JSON.stringify(name)} + " oracle mismatch");`);
  let pass, attempt = 0;
  do {
    attempt++;
    const cold = measureCold(labels, work, gate);
    const byName = {}, m1c = {};
    for (const [name, url] of labels) {
      const w = (k) => JSON.parse(run(work.warmProgram(url, k), ["--expose-gc"]));
      byName[name] = { M2: dist(w("M2"), gate), M3a: dist(w("M3a"), gate) };
      m1c[name] = dist(w("M1c"), gate);
    }
    const C = Object.fromEntries(Object.entries(cold).map(([k, v]) => [k, dist(v, gate)]));
    // G-0 bootstrap: no base engine yet, so the base and PR values come from
    // the same run and rule (c) compares the PR against itself (no regression).
    const sameBase = (cur, ours) => ({ base: cur?.median ?? ours.median, baseP95: cur?.p95 ?? ours.p95 });
    pass = {
      M1: { ours: C.ours.median, ref: C.ref.median, ...sameBase(C.base, C.ours) },
      M2: { ours: byName.ours.M2.median, ref: byName.ref.M2.median, ...sameBase(byName.base?.M2, byName.ours.M2) },
      M3a: { ours: byName.ours.M3a.median, ref: byName.ref.M3a.median, ...sameBase(byName.base?.M3a, byName.ours.M3a) },
      M1c: { ours: m1c.ours.median, ref: m1c.ref.median, ...sameBase(m1c.base, m1c.ours) },
      M2_fam2: { ours: null }, M1b: { ours: null }, M1d: { ours: null },
    };
    pass.decision = gate.decideSpeed(pass, { ...work.METRICS, M2_fam2: {} });
    Object.assign(pass.decision.metrics, {
      M2_fam2: { verdict: "na", reason: "no families before B1; harness records zero-family M2 only" },
      M1b: { verdict: "follow-up", reason: "browser harness: bench/browser-metrics.mjs" },
      M1d: { verdict: "follow-up", reason: "monolith extra fetch is zero; split fetch from G-B1" },
    });
  } while (pass.decision.verdict === "void" && attempt < 3);
  // SZ-A9: M1/M1c for both variants (info only, never gating). Same oracle programs
  // as the gating metrics; OD12 drops the snapshot whenever M1 stays under its cap
  // without it. Failures here never fail the job.
  let snapshot = null;
  if (snapshotPlainUrl) {
    try {
      const snapCold = measureCold([["plain", snapshotPlainUrl], ["ours", oursUrl], ["ref", refUrl]].filter(([, u]) => u), work, gate);
      const by = Object.fromEntries(Object.entries(snapCold).map(([k, v]) => [k, dist(v, gate)]));
      const plainM1c = dist(JSON.parse(run(work.warmProgram(snapshotPlainUrl, "M1c"), ["--expose-gc"])), gate);
      snapshot = {
        plainOut: work.SNAPSHOT?.plainOut ?? "tmp/no-snapshot",
        snapshotOut: work.SNAPSHOT?.snapshotOut ?? "dist",
        M1: { plain: by.plain?.median ?? null, snapshot: by.ours?.median ?? pass.M1.ours, ref: by.ref?.median ?? pass.M1.ref, deltaMs: by.plain && by.ours ? by.plain.median - by.ours.median : null, cap: work.METRICS.M1.absolute },
        M1c: { plain: plainM1c.median, snapshot: pass.M1c.ours, ref: pass.M1c.ref },
        note: "info only; OD12 drops the snapshot whenever M1 stays under its cap without it",
      };
    } catch (e) {
      snapshot = { error: String(e.message).slice(0, 200), note: "snapshot-less measurement unavailable; gating metrics unaffected" };
    }
  } else {
    snapshot = { unavailable: true, note: "no snapshot-less build; gating metrics unaffected" };
  }
  const sizes = fetch.referenceFileSizes(refRoot);
  const browserSizes = fetch.referenceBrowserSizes(refRoot);
  if (browserSizes.files.length === 0) ownerNotices.push(`reference browser entry ${browserSizes.entry ?? "unresolved"} not resolvable from package metadata; reporting the entry file only (OD1: caps do not move without a decision)`);
  else if (Math.abs(browserSizes.gzip - work.JB.TOTAL) / work.JB.TOTAL > 0.01) ownerNotices.push(`reference browser JS gzip ${browserSizes.gzip} (${browserSizes.entry}, ${browserSizes.files.length} file(s)) differs >1% from JB_TOTAL ${work.JB.TOTAL} (OD1: caps do not move without a decision)`);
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
    snapshot,
    sizes: {
      totalRaw: sizes.raw, totalGzip: sizes.gzip, files: sizes.files.length,
      browserEntry: browserSizes.entry, browserFiles: browserSizes.files, browserRaw: browserSizes.raw, browserGzip: browserSizes.gzip,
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
  const s = r.snapshot ?? {};
  const snapLines = s.M1 ? [
    `Snapshot comparison (SZ-A9, OD12, info only): M1 plain ${fmt(s.M1.plain, 1)} ms vs snapshot ${fmt(s.M1.snapshot, 1)} ms (ref ${fmt(s.M1.ref, 1)} ms), delta ${fmt(s.M1.deltaMs, 1)} ms, cap ${fmt(s.M1.cap, 1)} ms; M1c plain ${fmt(s.M1c?.plain)} ms vs snapshot ${fmt(s.M1c?.snapshot)} ms (ref ${fmt(s.M1c?.ref)} ms).`,
    `Plain kernel: ${s.plainOut}; snapshot kernel: ${s.snapshotOut}. Keep/drop per OD12.`,
  ] : [`Snapshot comparison unavailable: ${s.note ?? s.error ?? "no build"}.`];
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
    ...snapLines, ``,
    ...openLines, ``,
    `Reference just-bash@3.6.0: ${r.sizes.files} shipped files, total JS ${r.sizes.totalRaw} B raw / ${r.sizes.totalGzip} B gzip; browser entry ${r.sizes.browserEntry ?? "?"} (${r.sizes.browserFiles?.length ?? "?"} file(s)) ${r.sizes.browserRaw ?? "?"} B raw / ${r.sizes.browserGzip ?? "?"} B gzip.`,
    `Command names: ours via ${r.names.ours?.via ?? "?"} (${r.names.ours?.count ?? "?"}), ref via ${r.names.ref?.via ?? "?"} (${r.names.ref?.count ?? "?"}).`,
    ...r.ownerNotices.map((n) => `Owner notice: ${n}`)].join("\n");
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main().catch((e) => { console.error(`bench failed: ${e.message}`); process.exit(1); });
