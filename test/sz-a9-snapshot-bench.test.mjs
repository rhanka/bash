// SZ-A9 (OD12): the snapshot comparison rows are info only. This file pins the two
// properties the design rests on: the A9 block never changes the recorded verdict,
// and a failure inside it is reported (results.json block + one summary line and one
// owner notice) instead of failing the job. No build, no bench run: the runner
// primitives are injected, so the block is exercised without a toolchain.
import assert from "node:assert/strict";
import { test } from "node:test";
import { renderMarkdown, runSnapshotComparison, snapshotMeasured, snapshotReport } from "../bench/run.mjs";
import { METRICS, SNAPSHOT } from "../bench/workloads.mjs";

const gate = { median: (xs) => xs[Math.floor(xs.length / 2)], p95: (xs) => xs[xs.length - 1] };
const work = { METRICS, SNAPSHOT, coldProgram: () => "cold", engineProgram: () => "warm" };
const dist = (xs) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });
// Instant primitives: the cold spawn answers a constant tCold, the warm loop answers
// per label, and dist is the real one.
const fastDeps = (over = {}) => ({
  buildPlain: () => '"plain"',
  run: () => JSON.stringify({ tCold: 20 }),
  measureWarm: (labels) => Object.fromEntries(labels.map(([n]) => [n, Array(9).fill(1)])),
  dist,
  ...over,
});

const baseResult = () => ({
  judgesFrom: "base judges /x", attempt: 1, verdict: "pass",
  metrics: { M1: { ours: 20, base: 21, ref: 100 }, M2: { ours: 0.1, base: 0.1, ref: 0.37 }, M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.0, base: 1.1, ref: 8.0 } },
  decision: { metrics: { M1: { verdict: "pass", ratio: 0.2 }, M2: { verdict: "pass", ratio: 0.27 }, M3a: { verdict: "pass", ratio: 0.09 }, M1c: { verdict: "pass", ratio: 0.13 } } },
  baseline: { M1c: { ref: 8.0, ours: 1.0, base: 1.1 } },
  sizes: { totalRaw: 1, totalGzip: 1, files: 1, browserEntry: "./b.js" },
  names: { ours: { via: "getCommandNames()", count: 12 }, ref: { via: "getCommandNames()", count: 85 } },
  ownerNotices: [], openBreaches: [],
});

test("a measured A9 block becomes rows and adds no verdict of its own", () => {
  const measured = snapshotReport({ kind: "info", plainOut: "tmp/no-snapshot", snapshotOut: "dist", cap: 25,
    M1: { plain: 24, snapshot: 20, ref: 100 }, M1c: { plain: 2.5, snapshot: 1.0, ref: 8.0 } });
  assert.equal(snapshotMeasured(measured), true);
  assert.equal(measured.M1.deltaMs, 4); // plain - snapshot
  assert.equal(measured.M1.cap, 25);
  assert.deepEqual(measured.M1c, { plain: 2.5, snapshot: 1.0, ref: 8.0 });
  // The block carries no decision field: the keep/drop call is OD12's, and nothing
  // shaped like a verdict can leak into the gate.
  assert.equal("verdict" in measured, false);
  assert.equal("decision" in measured, false);
  assert.match(measured.note, /info only/);
});

test("the A9 rows never change the verdict or the table of a result", () => {
  // Every line that is not part of the A9 block: the comparison lives on its own
  // lines, so the gating content must stay byte-identical whatever it reports.
  const gatingLines = (md) => md.split("\n").filter((l) => !/^Snapshot comparison |^Plain kernel: /.test(l));
  const plain = baseResult();
  const withoutBlock = gatingLines(renderMarkdown(plain, work));
  const info = snapshotReport({ kind: "info", plainOut: "tmp/no-snapshot", snapshotOut: "dist", cap: 25,
    M1: { plain: 900, snapshot: 20, ref: 100 }, M1c: { plain: 40, snapshot: 1.0, ref: 8.0 } });
  // Absurd A9 numbers on purpose: over the cap and over the M1c target, they must
  // still not move the verdict, the metric table or the exit code.
  const failed = snapshotReport({ kind: "error", stage: "timing", error: "boom" });
  const gone = snapshotReport({ kind: "unavailable", reason: "no snapshot-less build" });
  for (const block of [info, failed, gone]) {
    const r = { ...baseResult(), snapshot: block };
    const md = renderMarkdown(r, work);
    assert.equal(r.verdict, "pass");
    assert.deepEqual(r.decision, plain.decision);
    assert.match(md, /Verdict: \*\*pass\*\*/);
    assert.deepEqual(gatingLines(md), withoutBlock);
  }
});

test("a failed A9 block is reported in the summary, as follow-up, never as a failure", () => {
  const failed = snapshotReport({ kind: "error", stage: "oracle", error: "plain oracle mismatch" });
  assert.equal(snapshotMeasured(failed), false);
  assert.equal(failed.error, "plain oracle mismatch");
  assert.equal(failed.stage, "oracle");
  assert.match(failed.note, /gating metrics unaffected/);
  const md = renderMarkdown({ ...baseResult(), snapshot: failed }, work);
  assert.match(md, /Snapshot comparison unavailable: snapshot-less measurement failed; reported only, gating metrics unaffected\./);
  assert.match(md, /Verdict: \*\*pass\*\*/);
  // Without any block at all the summary stays valid and says so.
  assert.match(renderMarkdown(baseResult(), work), /Snapshot comparison unavailable: /);
});

test("the A9 block prints M1 plain vs snapshot vs ref with the OD12 cap", () => {
  const info = snapshotReport({ kind: "info", plainOut: "tmp/no-snapshot", snapshotOut: "dist", cap: 25,
    M1: { plain: 24.25, snapshot: 20.5, ref: 146 }, M1c: { plain: 2.5, snapshot: 1.0, ref: 8.0 } });
  const md = renderMarkdown({ ...baseResult(), snapshot: info }, work);
  assert.match(md, /Snapshot comparison \(SZ-A9, OD12, info only\): M1 plain 24\.3 ms vs snapshot 20\.5 ms \(ref 146\.0 ms\), delta 3\.8 ms, cap 25\.0 ms; M1c plain 2\.500 ms vs snapshot 1\.000 ms \(ref 8\.000 ms\)\./);
  assert.match(md, /Plain kernel: tmp\/no-snapshot; snapshot kernel: dist\. Keep\/drop per OD12\./);
});

test("the comparison reports an unavailable variant instead of throwing", async () => {
  for (const buildPlain of [() => null, () => { throw new Error("toolchain missing"); }]) {
    const out = await runSnapshotComparison({ prRoot: "/nonexistent", work, gate, deps: fastDeps({ buildPlain }) });
    assert.equal(out.kind, "unavailable");
    assert.match(snapshotReport(out).note, /gating metrics unaffected/);
  }
});

test("a plain-variant oracle or timing failure is returned as an error stage", async () => {
  const oracle = await runSnapshotComparison({ prRoot: "/x", oursUrl: '"ours"', refUrl: '"ref"', work, gate,
    deps: fastDeps({ run: () => { throw new Error("plain oracle mismatch"); } }) });
  assert.equal(oracle.kind, "error");
  assert.equal(oracle.stage, "oracle");
  const timing = await runSnapshotComparison({ prRoot: "/x", oursUrl: '"ours"', refUrl: '"ref"', work, gate,
    deps: fastDeps({ measureWarm: () => { throw new Error("M1c sample loop overrun"); } }) });
  assert.equal(timing.stage, "timing");
  assert.match(timing.error, /loop overrun/);
});

test("the A9 rows are measured on the plain variant next to snapshot and ref", async () => {
  const seen = [];
  const out = await runSnapshotComparison({ prRoot: "/x", oursUrl: '"ours"', refUrl: '"ref"', work, gate,
    deps: fastDeps({
      run: () => JSON.stringify({ tCold: 24 }),
      measureWarm: (labels, w, g, ws, opts) => { seen.push({ labels: labels.map(([n]) => n), opts }); return Object.fromEntries(labels.map(([n]) => [n, [1, 2, 3]])); },
    }) });
  assert.deepEqual(seen[0].labels, ["plain", "snapshot", "ref"]);
  assert.equal(seen[0].opts.kind, "M1c"); // the M1c method, not a fresh-process cold start
  assert.equal(out.kind, "info");
  assert.equal(out.M1.plain, 24);
  assert.equal(out.M1.snapshot, 24);
  assert.equal(out.M1c.plain, 2);
  // Without the reference label the block still reports what it measured.
  const noRef = await runSnapshotComparison({ prRoot: "/x", oursUrl: '"ours"', refUrl: null, work, gate, deps: fastDeps() });
  assert.equal(noRef.kind, "info");
  assert.equal(noRef.M1c.ref, null);
});

test("the A9 variant builds under tmp/no-snapshot and never touches dist", () => {
  assert.equal(SNAPSHOT.env, "SZ_NO_SNAPSHOT");
  assert.equal(SNAPSHOT.build, "tools/build.mjs");
  assert.equal(SNAPSHOT.plainOut, "tmp/no-snapshot");
  assert.equal(SNAPSHOT.snapshotOut, "dist");
  assert.equal(SNAPSHOT.plainOut.startsWith("tmp/"), true);
});
