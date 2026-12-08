import assert from "node:assert/strict";
import { test } from "node:test";
import { checkValidity, decideMetric, decideSpeed, isRegression, median, p95 } from "../bench/speed-gate.mjs";
import { METRICS } from "../bench/workloads.mjs";

test("median and nearest-rank p95 match the L2 harness convention", () => {
  assert.equal(median([3, 1, 2]), 2);
  assert.equal(median([4, 1, 2, 3]), 2.5);
  assert.equal(p95([1, 2, 3, 4]), 4);
});

test("the Annex H regression gate fails only past both max(10%, floor) and the p95 spread", () => {
  assert.equal(isRegression(11, 10, 12, "ms"), false); // +1.0: past 10% but inside the spread
  assert.equal(isRegression(12, 10, 10.5, "ms"), true); // +2.0: past both
  assert.equal(isRegression(10.5, 10, 12, "ms"), false); // exactly max(10%, 0.5): not exceeding
  assert.equal(isRegression(0.075, 0.05, 0.055, "subMs"), true); // +0.025 past the 0.02 sub-ms floor and the spread
  assert.equal(isRegression(9, 10, 12, "ms"), false); // improvement is never a regression
});

test("validity pins the reference to 0.6x-1.25x of the recorded value", () => {
  assert.deepEqual(checkValidity(118.8, 118.8).valid, true);
  assert.equal(checkValidity(200, 118.8).valid, false);
  assert.equal(checkValidity(50, 118.8).valid, false);
  const pending = checkValidity(3, null); // M1c/M1b/M1d: G-0 records the baseline first
  assert.equal(pending.valid, true);
  assert.equal(pending.pending, true);
});

test("M1c floors the reference at 6.0 ms before the 0.50x ratio", () => {
  const pass = decideMetric({ ours: 2.0, ref: 0.7, base: null, baseP95: null, cap: METRICS.M1c });
  assert.equal(pass.verdict, "pass"); // 2.0 / max(0.7, 6.0) = 0.33 (ref inside the recorded validity band)
  const fail = decideMetric({ ours: 3.2, ref: 0.7, base: null, baseP95: null, cap: METRICS.M1c });
  assert.equal(fail.verdict, "fail"); // 3.2 / 6.0 = 0.53 > 0.50
});

test("a new cap breach fails the gate even when the ratio passes", () => {
  const breach = { M3a: { ours: 0.08, ref: 0.42, base: 0.05, baseP95: 0.055 } }; // ratio 0.19 ok, absolute 0.070 breached, base clean
  const out = decideSpeed(breach, METRICS);
  assert.equal(out.verdict, "fail");
  assert.equal(out.metrics.M3a.verdict, "fail");
  assert.equal(out.metrics.M3a.checks.absolute, false);
  assert.equal(out.metrics.M3a.checks.ratio, true);
  assert.deepEqual(out.openBreaches, []);
});

test("a cap breached on both base and PR with no regression is an open breach, never a fail", () => {
  // G-0 M2 row: ratio 0.752 > 0.54 and 0.236 > 0.20 on both, PR below base.
  const both = { M2: { ours: 0.236, ref: 0.314, base: 0.237, baseP95: 0.24 } };
  const out = decideSpeed(both, METRICS);
  assert.equal(out.metrics.M2.verdict, "open breach");
  assert.equal(out.verdict, "pass");
  assert.equal(out.openBreaches.length, 1);
  assert.deepEqual(
    { ...out.openBreaches[0], ratio: Number(out.openBreaches[0].ratio.toFixed(3)) },
    { metric: "M2", ours: 0.236, base: 0.237, ref: 0.314, ratio: 0.752, ratioCap: 0.54, absolute: 0.2 },
  ); // machine-readable for the G1 gate, ratio to just-bash included
});

test("a regression on top of an open breach fails the gate", () => {
  const regressed = { M2: { ours: 0.3, ref: 0.314, base: 0.237, baseP95: 0.24 } }; // both breach, PR grows past max(10%, floor) and the spread
  const out = decideSpeed(regressed, METRICS);
  assert.equal(out.metrics.M2.verdict, "fail");
  assert.equal(out.metrics.M2.checks.regression, false);
  assert.equal(out.verdict, "fail");
  assert.deepEqual(out.openBreaches, []);
});

test("a ratio breach fails the gate even when the absolute passes", () => {
  const out = decideSpeed({ M1: { ours: 24, ref: 100, base: null, baseP95: null } }, METRICS);
  assert.equal(out.verdict, "fail"); // 24/100 = 0.24 > 0.21, 24 <= 25
});

test("an invalid reference voids the metric and the run, never a pass", () => {
  const out = decideSpeed({ M2: { ours: 0.1, ref: 5.0, base: null, baseP95: null } }, METRICS);
  assert.equal(out.metrics.M2.verdict, "void");
  assert.equal(out.verdict, "void");
});

test("provisional and unmeasured metrics never fail the gate", () => {
  const out = decideSpeed({
    M1: { ours: 20, ref: 118.8, base: null, baseP95: null },
    M1d: { ours: 99, ref: 0.01, base: null, baseP95: null }, // absurd values, still provisional
    M2_fam2: { ours: null },
  }, { ...METRICS, M2_fam2: {} });
  assert.equal(out.metrics.M1d.verdict, "provisional");
  assert.equal(out.metrics.M2_fam2.verdict, "na");
  assert.equal(out.verdict, "pass");
});

test("the shipped caps match SZ §8.3", () => {
  assert.deepEqual([METRICS.M1.ratioCap, METRICS.M1.absolute], [0.21, 25]);
  assert.deepEqual([METRICS.M2.ratioCap, METRICS.M2.absolute], [0.54, 0.20]);
  assert.deepEqual([METRICS.M3a.ratioCap, METRICS.M3a.absolute], [0.20, 0.070]);
  assert.deepEqual([METRICS.M1c.ratioCap, METRICS.M1c.absolute, METRICS.M1c.floorRef], [0.50, 3.0, 6.0]);
  assert.equal(METRICS.M1b.absolute, null);
  assert.equal(METRICS.M1d.absolute, null);
});
