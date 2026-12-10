// M2x (deferred instantiation): "new Bash() + first exec" is reported, info only.
// This file pins the three properties the owner asked for: the row is produced from
// a measurement, it never changes a gating line or the verdict, and a failure inside
// it lands as a reported follow-up instead of a job failure. No build, no bench run:
// the runner primitives are injected.
import assert from "node:assert/strict";
import { test } from "node:test";
import { m2xMeasured, m2xReport, renderMarkdown, runM2xComparison } from "../bench/run.mjs";
import { METRICS, M2X_WARMUP_CALLS, SNAPSHOT, WARM_CALLS, WARM_MS, m2xWarmProgram } from "../bench/workloads.mjs";

const gate = { median: (xs) => xs[Math.floor(xs.length / 2)], p95: (xs) => xs[xs.length - 1] };
const work = { METRICS, SNAPSHOT, coldProgram: () => "cold", engineProgram: () => "warm", m2xWarmProgram };
const dist = (xs) => ({ median: gate.median(xs), p95: gate.p95(xs), n: xs.length });
// One spawn per label, answered with that label's samples: the injected `run` keeps
// the block hermetic and lets a test see which program was handed to the runner.
const deps = (samplesByLabel = {}, over = {}) => {
  const seen = [];
  return {
    seen,
    deps: {
      run: (program) => {
        seen.push(program);
        const label = seen.length - 1;
        return JSON.stringify(samplesByLabel[label] ?? [1, 2, 3]);
      },
      dist,
      ...over,
    },
  };
};

const baseResult = () => ({
  judgesFrom: "base judges /x", attempt: 1, verdict: "pass",
  metrics: { M1: { ours: 20, base: 21, ref: 100 }, M2: { ours: 0.1, base: 0.1, ref: 0.37 }, M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.0, base: 1.1, ref: 8.0 } },
  decision: { metrics: { M1: { verdict: "pass", ratio: 0.2 }, M2: { verdict: "pass", ratio: 0.27 }, M3a: { verdict: "pass", ratio: 0.09 }, M1c: { verdict: "pass", ratio: 0.13 } } },
  baseline: { M1c: { ref: 8.0, ours: 1.0, base: 1.1 } },
  sizes: { totalRaw: 1, totalGzip: 1, files: 1, browserEntry: "./b.js" },
  names: { ours: { via: "getCommandNames()", count: 12 }, ref: { via: "getCommandNames()", count: 85 } },
  ownerNotices: [], openBreaches: [],
});

const m2xLines = (md) => md.split("\n").filter((l) => l.startsWith("M2x "));

test("a measured M2x block becomes one info row and carries no verdict", () => {
  const info = m2xReport({ kind: "info", n: 900, medians: { ours: 1.42, base: 1.5, ref: 1.4 } });
  assert.equal(m2xMeasured(info), true);
  assert.equal(info.ours, 1.42);
  assert.equal(info.base, 1.5);
  assert.equal(info.ref, 1.4);
  assert.equal(info.n, 900);
  // Nothing shaped like a verdict can leak out of this block.
  assert.equal("verdict" in info, false);
  assert.equal("decision" in info, false);
  assert.match(info.note, /info only/);
  const md = renderMarkdown({ ...baseResult(), m2x: info }, work);
  assert.equal(m2xLines(md).length, 1);
  assert.match(md, /M2x \(deferred instantiation, info only\): new Bash\(\) \+ first exec\("echo hi"\) ours 1\.420 ms, base 1\.500 ms, ref 1\.400 ms \(samples: 900\); construction and first exec counted together, no gate\./);
  const counted = m2xReport({ kind: "info", n: 900, counts: { ours: 900, base: 800, ref: 700 }, medians: { ours: 1.42, base: 1.5, ref: 1.4 } });
  assert.match(renderMarkdown({ ...baseResult(), m2x: counted }, work), /\(samples: ours 900, base 800, ref 700\)/);
  assert.doesNotMatch(counted.note, /unchanged/);
});

test("the M2x row never changes a gating line, a metric or the verdict", () => {
  const gatingLines = (md) => md.split("\n").filter((l) => !l.startsWith("M2x "));
  const without = gatingLines(renderMarkdown(baseResult(), work));
  const blocks = [
    m2xReport({ kind: "info", n: 900, medians: { ours: 99, base: 99, ref: 0.4 } }), // absurd on purpose
    m2xReport({ kind: "error", stage: "timing", error: "boom" }),
    m2xReport({ kind: "unavailable", reason: "no engine staged" }),
    m2xReport(undefined),
  ];
  for (const m2x of blocks) {
    const r = { ...baseResult(), m2x };
    const md = renderMarkdown(r, work);
    assert.equal(r.verdict, "pass");
    assert.deepEqual(r.decision, baseResult().decision);
    assert.deepEqual(r.metrics, baseResult().metrics);
    assert.match(md, /Verdict: \*\*pass\*\*/);
    assert.deepEqual(gatingLines(md), without);
  }
  // A result without the block at all still renders the row's unavailable line.
  assert.match(renderMarkdown(baseResult(), work), /M2x unavailable: /);
});

test("a failed M2x measurement is reported as follow-up, never as a failure", () => {
  const failed = m2xReport({ kind: "error", stage: "timing", error: "M2x sample loop overrun" });
  assert.equal(m2xMeasured(failed), false);
  assert.equal(failed.stage, "timing");
  assert.match(failed.note, /gating metrics unaffected/);
  const md = renderMarkdown({ ...baseResult(), m2x: failed }, work);
  assert.match(md, /M2x unavailable: M2x measurement failed; reported only, gating metrics unaffected\./);
  assert.match(md, /Verdict: \*\*pass\*\*/);
});

test("the M2x program builds a fresh shell per sample and times it with its first exec", () => {
  const program = m2xWarmProgram('"ours"');
  assert.match(program, /const \{ Bash \} = await import\("ours"\);/);
  assert.match(program, new RegExp(`for \\(let i = 0; i < ${M2X_WARMUP_CALLS}; i\\+\\+\\) \\{ const b = new Bash\\(\\); await b\\.exec\\("echo hi"\\); \\}`));
  // The clock covers `new Bash()` and the first exec: the deferral moves cost between them.
  assert.match(program, /const f = performance\.now\(\); const b = new Bash\(\); const r = await b\.exec\("echo hi"\); const ms = performance\.now\(\) - f;/);
  assert.match(program, new RegExp(`while \\(samples\\.length < ${WARM_CALLS} \\|\\| performance\\.now\\(\\) - start < ${WARM_MS}\\)`));
  assert.match(program, /oracle mismatch/);
});

test("the M2x comparison times ours, base and ref with one spawn each", async () => {
  const perEngine = { ours: [1, 2, 3], base: [4, 5, 6], ref: [7, 8, 9] };
  const { seen, deps: d } = deps({}, {
    run: (program) => { seen.push(program); return JSON.stringify(perEngine[/import\("([^"]+)"\)/.exec(program)[1]]); },
  });
  const out = await runM2xComparison({ oursUrl: '"ours"', baseUrl: '"base"', refUrl: '"ref"', work, gate, prRoot: "/x", deps: d });
  assert.equal(out.kind, "info");
  // Three interleaved rounds, one spawn per engine and per round.
  assert.equal(seen.length, 9);
  assert.deepEqual(out.medians, { ours: 2, base: 5, ref: 8 });
  // n counts the samples of one label (3 rounds of one engine), not the sum over
  // engines; the medians above carry each engine's own samples.
  assert.equal(out.n, 9);
  // Without a staged base the block reports the two engines it has.
  const noBase = await runM2xComparison({ oursUrl: '"ours"', baseUrl: null, refUrl: '"ref"', work, gate, prRoot: "/x", deps: deps().deps });
  assert.equal(noBase.kind, "info");
  assert.equal(noBase.medians.base, undefined);
});

test("a broken M2x comparison reports an error stage instead of throwing", async () => {
  const boom = await runM2xComparison({ oursUrl: '"ours"', refUrl: '"ref"', work, gate, prRoot: "/x",
    deps: deps({}, { run: () => { throw new Error("oracle mismatch"); } }).deps });
  assert.equal(boom.kind, "error");
  assert.equal(boom.stage, "timing");
  assert.match(boom.error, /oracle mismatch/);
  const gone = await runM2xComparison({ work, gate, prRoot: "/x" });
  assert.equal(gone.kind, "unavailable");
  assert.match(m2xReport(gone).note, /gating metrics unaffected/);
});

test("M2x times the construction and the first exec together", () => {
  const program = m2xWarmProgram('"ours"');
  assert.match(program, /const f = performance\.now\(\); const b = new Bash\(\); const r = await b\.exec\(/);
});

test("M2x collects many samples without spreading them as arguments", async () => {
  const many = JSON.stringify(Array.from({ length: 300_000 }, () => 0.1));
  const out = await runM2xComparison({ oursUrl: '"ours"', work: { m2xWarmProgram: () => "" }, gate: {}, prRoot: ".",
    deps: { run: () => many, dist: (xs) => ({ median: xs[0] }) } });
  assert.equal(out.kind, "info");
  assert.equal(out.n, 300_000);
});

test("warm samples are appended without a spread, whatever their count", async () => {
  const { appendSamples } = await import("../bench/run.mjs");
  const many = JSON.stringify(Array.from({ length: 500_000 }, (_, i) => i));
  const out = appendSamples([1], many);
  assert.equal(out.length, 500_001);
  assert.equal(out[500_000], 499_999);
});
