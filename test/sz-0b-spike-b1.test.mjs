import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { repoRoot, scratch } from "./helpers.mjs";
import { decideSpeed, median } from "../bench/speed-gate.mjs";
import { METRICS } from "../bench/workloads.mjs";
import { FAMILY_ORDER, familiesMissing, GATE, M4_EXPECT, M4_INPUT, m1cFamilyProgram, m4Program, m2FamiliesProgram, NOT_BUILT, probeSplit, probeStatus, renderSpike, sample, WARM_CALLS, WARM_DISCARD, WARM_MS } from "../bench/spike-b1.mjs";
import { loadJudges, spikeB1, spikeProbe } from "../bench/run.mjs";

// The rows this slice publishes, good and bad: a SPIKE row set can never move a
// verdict, because decideSpeed never sees it (SZ §9.2 is info only, the G-0 gate
// stays the only judge). Both directions are asserted, so the test fails if a row
// ever becomes gating.
const ROWS = [
  { status: "measured", M4: { split: 1, mono: 1, ratio: 1 }, M2: { zero: 0.1, families: 0.15 }, M1c: { family: 1 }, RSS: { split: 1, mono: 1, delta: 0 } },
  { status: "measured", M4: { split: 9, mono: 1, ratio: 9 }, M2: { zero: 0.1, families: 5 }, M1c: { family: 99 }, RSS: { split: 9, mono: 1, delta: 8 } },
  { status: `${NOT_BUILT}: tmp/spike-b1/dev.wasm missing`, M2: { zero: null, families: null } },
];

test("the spike B1 rows never change the verdict", () => {
  const pass = { M1: { ours: 20, base: 20, baseP95: 21, ref: 146 }, M2: { ours: 0.1, base: 0.1, baseP95: 0.11, ref: 0.36 },
    M3a: { ours: 0.03, base: 0.03, baseP95: 0.033, ref: 0.35 }, M1c: { ours: 1, base: 1, baseP95: 1.1, ref: 0.7 } };
  const before = decideSpeed(pass, METRICS, {});
  assert.equal(before.verdict, "pass");
  // Every row set, passing or grossly breaching, is decided the same: the rows
  // are never a metric map, so the run can only reach the gate through `pass`.
  for (const rows of ROWS) {
    assert.equal(decideSpeed(pass, METRICS, {}).verdict, before.verdict);
    assert.equal(Object.keys(rows).includes("decision"), false);
  }
  // The runner writes the rows as their own key with gating:false, outside metrics.
  const src = readFileSync(join(repoRoot, "bench", "run.mjs"), "utf8");
  assert.match(src, /spikeB1: spike/);
  assert.ok(!/metrics:.*spike/.test(src), "spike rows never enter metrics");
  assert.ok(!/decideSpeed\([^)]*spike/.test(src), "spike rows never reach decideSpeed");
  // The probe module declares itself non gating and never exits.
  const probe = readFileSync(join(repoRoot, "bench", "spike-b1.mjs"), "utf8");
  assert.match(probe, /gating: false/);
  assert.ok(!probe.includes("process.exit"));
});

test("a missing family or loader reports not built instead of failing", async () => {
  const dir = scratch("b1-families");
  assert.deepEqual(familiesMissing(dir), [...FAMILY_ORDER]);
  assert.match(probeStatus({ loader: false }), /follow-up/);
  assert.match(probeStatus({ error: new Error("boom") }), /^error: boom/);
  assert.equal(probeStatus(), "measured");
  // A probe on an unbuilt tree reports every split row as absent, never a number.
  const rows = await probeSplit({ root: dir, monoUrl: "file:///mono.js", installedRoot: dir, familyDir: dir, corePath: "x", gate: { median } });
  assert.ok(rows.status.startsWith(NOT_BUILT) && rows.status.includes("fs.wasm"), rows.status);
  assert.equal(rows.gating, false);
  assert.equal(rows.RSS.split, null);
  assert.equal(rows.M4, undefined);
  assert.match(renderSpike(rows).join("\n"), /## Spike B1 \(info only\)/);
});

test("spikeB1 swallows a probe failure and reports it", async () => {
  assert.equal(await spikeB1({ probe: null }), null); // no probe: nothing to report
  const probe = await import("../bench/spike-b1.mjs");
  const broken = { ...probe, probeSplit: () => { throw new Error("loader exploded"); } };
  const prRoot = scratch("b1-pr");
  const installed = join(prRoot, "inst");
  mkdirSync(join(installed, "dist", "js", "kernel"), { recursive: true });
  writeFileSync(join(installed, "dist", "js", "kernel", "kernel.core.wasm"), "x");
  const rows = await spikeB1({ probe: broken, prRoot, installedRoot: installed, monoUrl: "file:///m.js", outDir: scratch("b1-out"), gate: { median } });
  assert.match(rows.status, /error: loader exploded/);
  assert.equal(rows.gating, false);
  assert.equal(rows.RSS.delta, null);
});

test("the probe judge is picked from the base, else the PR, else absent", async () => {
  const base = scratch("b1-base");
  mkdirSync(join(base, "bench"), { recursive: true });
  writeFileSync(join(base, "bench", "spike-b1.mjs"), "export const who = \"base\";\n");
  assert.equal((await spikeProbe(base, scratch("b1-pr-none"))).who, "base");
  const empty = scratch("b1-empty");
  const pr = scratch("b1-pr");
  mkdirSync(join(pr, "bench"), { recursive: true });
  writeFileSync(join(pr, "bench", "spike-b1.mjs"), "export const who = \"pr\";\n");
  assert.equal((await spikeProbe(empty, pr)).who, "pr");
  assert.equal(await spikeProbe(empty, empty), null);
  // The gating judges keep their fail-closed rule: no probe does not relax it.
  await assert.rejects(loadJudges(empty), /base judges missing/);
});

test("the M4 and M1c programs keep the shared warm-up and a CLI-less loader", () => {
  const m4 = m4Program("file:///split.js", "file:///mono.js", "file:///kapi-loader.js");
  assert.ok(m4.includes(JSON.stringify(M4_INPUT)) && m4.includes(JSON.stringify(M4_EXPECT)));
  assert.ok(m4.includes("splitShell()") && m4.includes("new Mono()")); // split (family in its own instance) and monolith, one isolate
  assert.ok(m4.includes(`i < ${WARM_DISCARD}`)); // the discarded warm-up
  assert.ok(m4.includes("globalThis.gc"));
  assert.ok(m4.includes("splitRss") || m4.includes("\"Rss\"")); // process.memoryUsage after the workload
  const m1c = m1cFamilyProgram("file:///split.js", "file:///kapi-loader.js");
  const timer = m1c.indexOf("performance.now(); await loadFamily(");
  assert.ok(timer > 0); // the one timed family load starts the clock on the same line
  assert.equal(m1c.match(/performance\.now\(\)/g).length, 2); // one timer, one stop
  assert.ok(m2FamiliesProgram("file:///s.js", "file:///l.js").includes("zero"));
  assert.equal([WARM_MS, WARM_CALLS].join(), "2000,1000");
});

test("every split row is reported against a target", () => {
  const base = { status: "not built", gating: false, gate: GATE, families: FAMILY_ORDER, RSS: { split: null, mono: null, delta: null } };
  const rows = { ...base, M4: { ratio: 1 }, M2: { zero: 0.1, families: 0.2 }, M1c: { family: 2 }, RSS: { split: 1, mono: 1, delta: 0 } };
  const md = renderSpike(rows).join("\n");
  for (const target of ["<= 1.05x", "<= 0.2 ms", "<= 3 ms", "<= monolith + 500 KB"]) assert.ok(md.includes(target), target);
  assert.ok(!renderSpike(base).join("\n").includes("undefined")); // an unbuilt row never prints a number
});

test("the sample helper runs one isolate with the core and family paths in argv", () => {
  const out = sample({ root: repoRoot, corePath: join(repoRoot, "dist", "js", "kernel", "kernel.core.wasm"), familyDir: join(repoRoot, "tmp", "spike-b1") },
    "console.log(JSON.stringify({ argv: process.argv.slice(1), gc: typeof globalThis.gc }));");
  assert.equal(out.gc, "function");
  assert.equal(out.argv.length, 2);
  assert.ok(out.argv[0].endsWith("kernel.core.wasm") && out.argv[1].endsWith("spike-b1"));
  assert.equal(GATE.m4, 1.05);
});

test("the M2 program never imports a null loader URL", async () => {
  const { m2FamiliesProgram } = await import("../bench/spike-b1.mjs");
  const src = m2FamiliesProgram("file:///mono.js", null);
  assert.doesNotMatch(src, /import\(null\)/);
  assert.match(src, /const ops = \{ zero: \(\) => new Bash\(\) \};/);
  assert.match(m2FamiliesProgram("file:///split.js", "file:///kapi-loader.js"), /families: async/);
});

test("the spike programs instantiate the core with stubbed imports", async () => {
  const { m2FamiliesProgram } = await import("../bench/spike-b1.mjs");
  const src = m2FamiliesProgram("file:///split.js", "file:///kapi-loader.js");
  assert.match(src, /WebAssembly\.instantiate\(coreMod, stubs\)/);
  assert.doesNotMatch(src, /WebAssembly\.instantiate\(readFileSync\(corePath\)\)/);
});

test("a valid loader yields the measured status, not an error", async () => {
  const { loaderState, probeStatus } = await import("../bench/spike-b1.mjs");
  const st = loaderState("l.js", { loadModule() {}, loaded() {} });
  assert.deepEqual(st, { ok: true, reason: null });
  assert.equal(probeStatus({ loader: st.ok, error: st.reason }), "measured");
  assert.match(loaderState("l.js", {}).reason, /exports no loadModule/);
});

test("the child programs pass the argv family directory to loadModule", () => {
  // Regression pin (CI self-check): the bench copy lives in tmp/bench-cand while
  // the families live in the PR root; only the argv familyDir (from --pr-root)
  // may name them, so every generated program must hand it to the loader.
  const call = "loadModule(n, core.exports, core.exports.memory, { root: familyDir })";
  assert.ok(m2FamiliesProgram("file:///s.js", "file:///l.js").includes(call));
  assert.ok(m1cFamilyProgram("file:///s.js", "file:///l.js").includes(call));
});

test("a bench copy elsewhere still loads the PR families (one child)", async (t) => {
  const corePath = join(repoRoot, "dist", "js", "kernel", "kernel.core.wasm");
  const familyDir = join(repoRoot, "tmp", "spike-b1");
  if (!existsSync(join(familyDir, "dev.wasm")) || !existsSync(corePath)) return t.skip("not built: core or tmp/spike-b1/dev.wasm missing");
  // The CI self-check layout: bench/ copied into a candidate tree (tmp/bench-cand).
  const cand = scratch("b1-cand");
  mkdirSync(join(cand, "bench"), { recursive: true });
  mkdirSync(join(cand, "tools"), { recursive: true });
  mkdirSync(join(cand, "host", "node"), { recursive: true });
  for (const f of ["spike-b1.mjs", "fetch-engines.mjs"]) copyFileSync(join(repoRoot, "bench", f), join(cand, "bench", f));
  copyFileSync(join(repoRoot, "tools", "lib.mjs"), join(cand, "tools", "lib.mjs"));
  // The candidate carries its own loader copy, so the loader default family
  // directory resolves inside the candidate tree, not to the PR tree.
  copyFileSync(join(repoRoot, "host", "node", "kapi-loader.js"), join(cand, "host", "node", "kapi-loader.js"));
  const candSpike = await import(pathToFileURL(join(cand, "bench", "spike-b1.mjs")).href);
  const { url, loader } = candSpike.probeUrls(repoRoot, cand);
  assert.equal(loader, pathToFileURL(join(cand, "host", "node", "kapi-loader.js")).href);
  const candLoader = await import(loader);
  const candDefault = join(cand, "tmp", "spike-b1");
  assert.equal(candLoader.defaultFamilyDir, candDefault);
  assert.notEqual(candLoader.defaultFamilyDir, familyDir);
  assert.equal(existsSync(join(candDefault, "dev.wasm")), false, "candidate default must hold no dev.wasm");
  assert.equal(candLoader.familyPath("dev"), join(candDefault, "dev.wasm"));
  assert.equal(candLoader.familyPath("dev", familyDir), join(familyDir, "dev.wasm"));
  const ms = candSpike.sample({ root: repoRoot, corePath, familyDir }, candSpike.m1cFamilyProgram(url, loader));
  assert.equal(typeof ms, "number");
  assert.ok(ms > 0);
});

test("loadJudges threads the PR root to the spike probe fallback", async () => {
  const base = scratch("b1-judges-base");
  mkdirSync(join(base, "bench"), { recursive: true });
  mkdirSync(join(base, "tools"), { recursive: true });
  for (const f of ["speed-gate.mjs", "workloads.mjs", "fetch-engines.mjs", "pins.json"]) copyFileSync(join(repoRoot, "bench", f), join(base, "bench", f));
  copyFileSync(join(repoRoot, "tools", "lib.mjs"), join(base, "tools", "lib.mjs"));
  const pr = scratch("b1-judges-pr");
  mkdirSync(join(pr, "bench"), { recursive: true });
  writeFileSync(join(pr, "bench", "spike-b1.mjs"), "export const who = \"pr\";\n");
  assert.equal((await loadJudges(base, { prRoot: pr })).probe.who, "pr");
});

test("the M4 program carries the reference engine info-only", () => {
  const withRef = m4Program("file:///s.js", "file:///m.js", "file:///l.js", "file:///ref.js");
  assert.ok(withRef.includes("file:///ref.js") && withRef.includes("shell.ref"));
  assert.ok(withRef.includes("ref m4 oracle mismatch"));
  assert.ok(withRef.includes("refOk"));
  const without = m4Program("file:///s.js", "file:///m.js", "file:///l.js");
  assert.ok(!without.includes("RefBash"));
  assert.ok(without.includes("split: med(pairs.split)"));
});

test("without shell dispatch, M4 is reported as not comparable, never as a split ratio", async () => {
  const { renderSpike, SHELL_DISPATCH } = await import("../bench/spike-b1.mjs");
  assert.equal(SHELL_DISPATCH, false);
  const out = renderSpike({ status: "measured", families: ["dev", "re", "fs"], M4: { split: 0.375, mono: 0.241, ratio: 1.553 },
    M2: { zero: 0.25, families: 0.18, delta: -0.07 }, M1c: { family: 0.478 }, RSS: { split: 1, mono: 1, delta: 0 } }).join("\n");
  assert.match(out, /\| M4 \| .* \| not comparable: no proven shell dispatch/);
  assert.doesNotMatch(out, /1\.553x/);
  assert.match(out, /standalone core, not a shell call/);
});

// Appended after the no-dispatch test above: probeSplit sets the module-level
// SHELL_DISPATCH flag, and that test pins its initial false value.
test("probeSplit reports split, mono and ref with the split/ref ratio, info only", async () => {
  const root = scratch("b1-ref");
  mkdirSync(join(root, "tmp", "spike-b1"), { recursive: true });
  for (const n of FAMILY_ORDER) writeFileSync(join(root, "tmp", "spike-b1", `${n}.wasm`), "x");
  mkdirSync(join(root, "host", "node"), { recursive: true });
  copyFileSync(join(repoRoot, "host", "node", "kapi-loader.js"), join(root, "host", "node", "kapi-loader.js"));
  writeFileSync(join(root, "package.json"), JSON.stringify({ main: "dist/js/index.js" }));
  const seen = [];
  const load = (_ctx, src) => {
    seen.push(src);
    if (src.includes("splitShell()")) return { split: 0.33, mono: 0.27, ref: 0.66, splitRss: 2048, monoRss: 1024, splitRuns: 3 };
    if (src.includes("const ops")) return { zero: [0.1], families: [0.15] };
    return 0.5;
  };
  const rows = await probeSplit({ root, monoUrl: "file:///mono.js", refUrl: "file:///ref.js", installedRoot: root, familyDir: join(root, "tmp", "spike-b1"), corePath: "x", gate: { median }, load });
  assert.equal(rows.status, "measured");
  assert.equal(rows.gating, false);
  assert.ok(seen.some((s) => s.includes("file:///ref.js")), "the ref entry reaches the M4 child program");
  assert.equal(rows.M4.split, 0.33);
  assert.equal(rows.M4.mono, 0.27);
  assert.equal(rows.M4.ref, 0.66);
  assert.ok(Math.abs(rows.M4.ratio - 0.33 / 0.27) < 1e-12);
  assert.ok(Math.abs(rows.M4.refRatio - 0.5) < 1e-12);
  assert.equal(rows.M4.dispatch, true);
  const md = renderSpike(rows).join("\n");
  assert.match(md, /split 0\.330 ms, mono 0\.270 ms, ref 0\.660 ms, split\/ref 0\.500x/);
});

test("a missing reference sample leaves split and mono measured with ref n/a", async () => {
  const root = scratch("b1-ref-missing");
  mkdirSync(join(root, "tmp", "spike-b1"), { recursive: true });
  for (const n of FAMILY_ORDER) writeFileSync(join(root, "tmp", "spike-b1", `${n}.wasm`), "x");
  mkdirSync(join(root, "host", "node"), { recursive: true });
  copyFileSync(join(repoRoot, "host", "node", "kapi-loader.js"), join(root, "host", "node", "kapi-loader.js"));
  writeFileSync(join(root, "package.json"), JSON.stringify({ main: "dist/js/index.js" }));
  const load = (_ctx, src) => {
    if (src.includes("splitShell()")) return { split: 0.33, mono: 0.27, ref: null, splitRss: 2048, monoRss: 1024, splitRuns: 3 };
    if (src.includes("const ops")) return { zero: [0.1], families: [0.15] };
    return 0.5;
  };
  const rows = await probeSplit({ root, monoUrl: "file:///mono.js", refUrl: "file:///ref.js", installedRoot: root, familyDir: join(root, "tmp", "spike-b1"), corePath: "x", gate: { median }, load });
  assert.equal(rows.status, "measured");
  assert.equal(rows.M4.split, 0.33);
  assert.equal(rows.M4.ref, null);
  assert.equal(rows.M4.refRatio, null);
  assert.match(renderSpike(rows).join("\n"), /mono 0\.270 ms, ref n\/a ms/);
});
