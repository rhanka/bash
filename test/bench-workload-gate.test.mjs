// Per-workload construct gate (owner decision 12/12): every construct workload is judged by
// ours/just-bash on the same runner, never by an absolute latency or a JavaScript calibration.
// No bench run and no build: the arms' spawn is injected, so these tests pin the properties the
// gate relies on: the ratio rule fails closed, the program re-checks the oracle after every timed
// iteration, the engines are interleaved round by round, and a broken measurement fails the gate
// instead of passing it.
import assert from "node:assert/strict";
import { test } from "node:test";
import { renderMarkdown, runWorkloadComparison } from "../bench/run.mjs";
import * as gate from "../bench/speed-gate.mjs";
import * as work from "../bench/workloads.mjs";

const { decideGrowth, decideWorkload, decideWorkloads } = gate;
const { PERF_GROWTH, PERF_MARGIN, PERF_ROUNDS, PERF_SAMPLES, PERF_WARMUP, PERF_WORKLOADS, perfProgram } = work;
const ids = PERF_WORKLOADS.map((w) => w.id);
const table = (times) => JSON.stringify(Object.fromEntries(ids.map((id) => [id, times])));
const OURS = "OURS_TOKEN", REF = "REF_TOKEN";

test("a workload passes under its ceiling and fails above it", () => {
  assert.equal(decideWorkload({ id: "w", ours: 1, ref: 10, ceiling: 0.2 }).verdict, "pass"); // ratio 0.1
  assert.equal(decideWorkload({ id: "w", ours: 1, ref: 10, ceiling: 0.1 }).verdict, "pass"); // equality is not a breach
  const over = decideWorkload({ id: "w", ours: 2, ref: 10, ceiling: 0.15 });
  assert.equal(over.verdict, "fail");
  assert.equal(over.ratio, 0.2);
  assert.match(over.reason, /ratio 0\.200 > 0\.15/);
});

test("a workload without two medians and a ceiling fails closed", () => {
  for (const bad of [
    { id: "w", ours: null, ref: 10, ceiling: 1 },
    { id: "w", ours: NaN, ref: 10, ceiling: 1 },
    { id: "w", ours: 1, ref: 0, ceiling: 1 },
    { id: "w", ours: 1, ref: null, ceiling: 1 },
    { id: "w", ours: 1, ref: 10, ceiling: null },
    { id: "w", ours: 1, ref: 10, ceiling: NaN },
  ]) {
    assert.equal(decideWorkload(bad).verdict, "fail", JSON.stringify(bad));
  }
  assert.match(decideWorkload({ id: "w", ours: 1, ref: 10, ceiling: null }).reason, /fails closed/);
});

test("the table verdict lists the workloads that breached their ceiling", () => {
  const all = decideWorkloads([{ id: "a", ours: 1, ref: 10, ceiling: 0.2 }, { id: "b", ours: 3, ref: 10, ceiling: 0.2 }]);
  assert.equal(all.verdict, "fail");
  assert.deepEqual(all.failures, ["b"]);
  assert.equal(all.rows.length, 2);
  assert.equal(decideWorkloads([{ id: "a", ours: 1, ref: 10, ceiling: 0.2 }]).verdict, "pass");
});

test("linearity compares the two of our own medians, and fails closed", () => {
  assert.equal(decideGrowth({ small: 1, large: 7.9, cap: 8 }).verdict, "pass");
  assert.equal(decideGrowth({ small: 1, large: 8, cap: 8 }).verdict, "fail");
  assert.equal(decideGrowth({ small: 0, large: 8, cap: 8 }).verdict, "fail");
  assert.equal(decideGrowth({ small: null, large: 8, cap: 8 }).verdict, "fail");
  assert.equal(decideGrowth({ small: 1, large: 8 }).verdict, "fail");
});

test("the program builds a fresh shell per workload and re-checks the oracle after the clock", () => {
  const program = perfProgram(`"${OURS}"`);
  for (const w of PERF_WORKLOADS) {
    assert.ok(program.includes(JSON.stringify(w.script)), w.id);
    assert.ok(program.includes(JSON.stringify(w.expect)), w.id);
  }
  assert.match(program, new RegExp(`const \\{ Bash \\} = await import\\("${OURS}"\\);`));
  assert.match(program, /for \(const \[id, script, expect, options\] of table\) \{/);
  assert.match(program, /const bash = new Bash\(options \?\? undefined\);/);
  assert.match(program, new RegExp(`for \\(let i = 0; i < ${PERF_WARMUP}; i\\+\\+\\)`));
  assert.match(program, new RegExp(`for \\(let i = 0; i < ${PERF_SAMPLES}; i\\+\\+\\) \\{ const t = performance\\.now\\(\\);`));
  // The oracle runs after the clock stopped, and the sample is only kept when it held.
  assert.match(program, /xs\.push\(performance\.now\(\) - t\); if \(r\.exitCode !== 0 \|\| r\.stderr !== "" \|\| r\.stdout !== expect\) throw new Error/);
  assert.match(program, /console\.log\(JSON\.stringify\(out\)\);/);
  assert.equal(PERF_WORKLOADS.filter((w) => w.lot === "l4").length, 7);
  assert.equal(PERF_WORKLOADS.filter((w) => w.lot === "l5").length, 2);
  for (const w of PERF_WORKLOADS) assert.ok(Number.isFinite(w.ceiling) && w.ceiling > 0, `${w.id} ceiling`);
});

test("every ceiling is the worst local ratio x PERF_MARGIN, rounded up to three decimals", () => {
  // ceil at three decimals, with the epsilon that keeps a float just under a half-boundary (0.255 x
  // 1.7 = 0.43349999999999994) on the mathematical value: 0.4335 rounds up to 0.434.
  const ceil3 = (x) => Math.ceil(x * 1000 - 1e-9) / 1000;
  assert.equal(ceil3(0.255 * PERF_MARGIN), 0.434);
  assert.equal(ceil3(0.5 * PERF_MARGIN), 0.85); // an exact three-decimal product is not pushed up
  for (const w of PERF_WORKLOADS) {
    assert.ok(Number.isFinite(w.local) && w.local > 0, `${w.id} local`);
    assert.equal(w.ceiling, ceil3(w.local * PERF_MARGIN), w.id);
  }
});

test("the comparison interleaves one spawn per engine and round, and judges the medians", () => {
  const seen = [];
  const run = (program) => {
    seen.push(program.includes(REF) ? "ref" : "ours");
    return program.includes(REF) ? table([10, 10, 10, 10, 10]) : table([0.1, 0.1, 0.1, 0.1, 0.1]);
  };
  const out = runWorkloadComparison({ oursUrl: `"${OURS}"`, refUrl: `"${REF}"`, work, gate, prRoot: "/x", deps: { run } });
  assert.equal(out.verdict, "pass");
  assert.equal(seen.length, 2 * PERF_ROUNDS);
  assert.deepEqual(seen, ["ours", "ref", "ref", "ours", "ours", "ref"]);
  for (const row of out.rows) {
    assert.equal(row.ours, 0.1);
    assert.equal(row.ref, 10);
    assert.ok(row.ratio < row.ceiling, row.id);
  }
  assert.equal(out.growth.growth, 1);
  for (const id of ids) assert.equal(out.counts.ours[id], PERF_ROUNDS * PERF_SAMPLES);
  assert.deepEqual(Object.keys(out.counts.ours), ids);
});

test("an incomplete or unusable measurement is rejected instead of pooled", () => {
  const batch = (ms) => Object.fromEntries(ids.map((id) => [id, Array(PERF_SAMPLES).fill(ms)]));
  const good = batch(1), last = ids.at(-1);
  const bad = {
    short: { ...good, [ids[0]]: good[ids[0]].slice(1) },
    missing: Object.fromEntries(ids.slice(1).map((id) => [id, good[id]])),
    unknown: { ...good, "l4-imaginary": good[ids[0]] },
    zero: { ...good, [last]: [0, ...good[last].slice(1)] },
    nulled: { ...good, [last]: [null, ...good[last].slice(1)] },
    negative: { ...good, [last]: [-1, ...good[last].slice(1)] },
  };
  for (const [label, payload] of Object.entries(bad)) {
    const out = runWorkloadComparison({ oursUrl: `"${OURS}"`, refUrl: `"${REF}"`, work, gate, prRoot: "/x",
      deps: { run: () => JSON.stringify(payload) } });
    assert.equal(out.verdict, "fail", label);
    assert.match(out.error, /incomplete measurement/, label);
    assert.deepEqual(out.rows, [], label);
  }
  // A whole batch still passes: 0.1 ms against 10 ms is under every ceiling of the table.
  const ok = runWorkloadComparison({ oursUrl: `"${OURS}"`, refUrl: `"${REF}"`, work, gate, prRoot: "/x",
    deps: { run: (program) => JSON.stringify(batch(program.includes(REF) ? 10 : 0.1)) } });
  assert.equal(ok.verdict, "pass");
  assert.deepEqual(Object.keys(ok.counts.ref), ids);
  for (const id of ids) assert.equal(ok.counts.ref[id], PERF_ROUNDS * PERF_SAMPLES);
});

test("a ceiling breach fails the gate, and a broken measurement fails instead of passing", () => {
  const tight = { ...work, PERF_WORKLOADS: PERF_WORKLOADS.map((w) => ({ ...w, ceiling: 0.001 })) };
  const at = (ms) => table(Array(PERF_SAMPLES).fill(ms));
  const run = (program) => (program.includes(REF) ? at(10) : at(1));
  const breach = runWorkloadComparison({ oursUrl: `"${OURS}"`, refUrl: `"${REF}"`, work: tight, gate, prRoot: "/x", deps: { run } });
  assert.equal(breach.verdict, "fail");
  assert.deepEqual(breach.failures, ids);
  const boom = runWorkloadComparison({ oursUrl: `"${OURS}"`, refUrl: `"${REF}"`, work, gate, prRoot: "/x",
    deps: { run: () => { throw new Error("l5-eval: oracle mismatch"); } } });
  assert.equal(boom.verdict, "fail");
  assert.match(boom.error, /oracle mismatch/);
  assert.deepEqual(boom.rows, []);
  const alone = runWorkloadComparison({ oursUrl: `"${OURS}"`, work, gate, prRoot: "/x" });
  assert.equal(alone.verdict, "fail");
  assert.match(alone.error, /no engine staged/);
});

test("the summary prints both medians and the ratio, and names a breached workload", () => {
  const at = { M1: { ours: 20, base: 20, ref: 118.8 }, M2: { ours: 0.236, base: 0.237, ref: 0.314 },
    M3a: { ours: 0.03, base: 0.03, ref: 0.35 }, M1c: { ours: 1.1, base: 1.0, ref: 8.2 } };
  const v = (verdict, ratio) => ({ verdict, ratio });
  const base = { judgesFrom: "x", attempt: 1, verdict: "fail", metrics: at,
    decision: { metrics: { M1: v("pass", 0.17), M2: v("pass", 0.75), M3a: v("pass", 0.09), M1c: v("pass", 0.18) } },
    baseline: { M1c: {} }, sizes: {}, openBreaches: [], ownerNotices: [], names: {} };
  const rows = [{ id: "l4-arithmetic", ours: 7.0049, ref: 24.8871, ratio: 0.2814, ceiling: 0.643, verdict: "pass" },
    { id: "l5-eval", ours: 14, ref: 10, ratio: 1.4, ceiling: 0.531, verdict: "fail" }];
  const md = renderMarkdown({ ...base,
    workloads: { verdict: "fail", rows, growth: { growth: 5.4, cap: 8, verdict: "pass" }, failures: ["l5-eval"] } }, work);
  assert.match(md, /## Construct workloads vs just-bash 3\.6\.0/);
  assert.match(md, /Gate: fail \(1\/2 under their ceiling\)\./);
  assert.match(md, /\| l4-arithmetic \| 7\.005 ms \| 24\.887 ms \| 0\.281 \| 0\.643 \| pass \|/);
  assert.match(md, /\| l5-eval \| 14\.000 ms \| 10\.000 ms \| 1\.400 \| 0\.531 \| fail \|/);
  assert.match(md, /Pattern strip\/replace stays linear: 50 KiB is 5\.40x the 10 KiB median \(cap 8x, pass\)\./);
  assert.match(renderMarkdown(base, work), /Construct workloads vs just-bash unavailable: no measurement\./);
});
