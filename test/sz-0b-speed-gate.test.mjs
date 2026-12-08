import assert from "node:assert/strict";
import { test } from "node:test";
import { checkValidity, decideMetric, decideSpeed, isOpenBreachExcess, isRegression, median, p95 } from "../bench/speed-gate.mjs";
import { METRICS, OPEN_BREACH_CEILING } from "../bench/workloads.mjs";

test("median and nearest-rank p95 match the L2 harness convention", () => {
  assert.equal(median([3, 1, 2]), 2);
  assert.equal(median([4, 1, 2, 3]), 2.5);
  assert.equal(p95([1, 2, 3, 4]), 4);
});

test("the Annex H regression gate judges the median against max(10%, floor) (SZ §8.3)", () => {
  // Median with a fixed relative floor: the p95 tail spread is tail noise, not
  // a median-shift gate, so it never masks a regression.
  assert.equal(isRegression(11, 10, 12, "ms"), false); // +1.0: at the 10% bound
  assert.equal(isRegression(12, 10, 100, "ms"), true); // +2.0: past the floor despite a huge tail spread
  assert.equal(isRegression(10.5, 10, 12, "ms"), false); // exactly max(10%, 0.5): not exceeding
  assert.equal(isRegression(0.075, 0.05, 0.055, "subMs"), true); // +0.025 past the 0.02 sub-ms floor
  assert.equal(isRegression(9, 10, 12, "ms"), false); // improvement is never a regression
});

test("isRegression fails closed when baseP95 or the floor is missing", () => {
  assert.equal(isRegression(11, 10, null, "ms"), true);
  assert.equal(isRegression(11, 10, undefined, "ms"), true);
  assert.equal(isRegression(11, 10, 12, "unknown"), true);
  assert.equal(isRegression(11, null, 12, "ms"), true);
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
    { metric: "M2", ours: 0.236, base: 0.237, ref: 0.314, ceiling: null, ratio: 0.752, ratioCap: 0.54, absolute: 0.2 },
  ); // machine-readable for the G1 gate, ratio to just-bash included
});

test("a regression on top of an open breach fails the gate", () => {
  const regressed = { M2: { ours: 0.3, ref: 0.314, base: 0.237, baseP95: 0.24 } }; // both breach, PR grows past max(10%, floor)
  const out = decideSpeed(regressed, METRICS);
  assert.equal(out.metrics.M2.verdict, "fail");
  assert.equal(out.metrics.M2.checks.regression, false);
  assert.equal(out.verdict, "fail");
  assert.deepEqual(out.openBreaches, []);
});

test("an open breach requires the SAME breached check on the base", () => {
  // Base breached only ratio (0.237/0.314 > 0.54 false? use clearer numbers):
  // Base ratio-breached but absolute-clean, PR absolute-breached but ratio-clean
  // must be a new fail, not an open breach.
  // M3a: ratioCap 0.20, absolute 0.070. Base 0.03/0.10 = 0.30 (ratio breach), 0.03 <= 0.070 (absolute clean).
  // PR 0.08/0.42 = 0.19 (ratio clean), 0.08 > 0.070 (absolute breach). Same-check fails -> fail.
  const mismatch = decideMetric({ ours: 0.08, ref: 0.42, base: 0.03, baseP95: 0.031, cap: METRICS.M3a });
  assert.equal(mismatch.verdict, "fail");
  // Same check on the base (absolute breach on both, ratio clean) is an open breach.
  const same = decideMetric({ ours: 0.08, ref: 0.42, base: 0.09, baseP95: 0.091, cap: METRICS.M3a });
  // Base 0.09/0.42 = 0.21 > 0.20 also ratio-breaches; PR ratio is clean so ratio side is trivially same,
  // and both breach absolute, so open breach when no regression. PR 0.08 vs base 0.09 is an improvement.
  assert.equal(same.verdict, "open breach");
});

test("a null base never yields an open breach (fail closed)", () => {
  const out = decideSpeed({ M2: { ours: 0.236, ref: 0.314, base: null, baseP95: null } }, METRICS);
  assert.equal(out.metrics.M2.verdict, "fail");
  assert.equal(out.verdict, "fail");
});

test("void is evaluated before fail so the retry loop runs", () => {
  const out = decideSpeed({
    M1: { ours: 24, ref: 100, base: null, baseP95: null }, // fail (ratio)
    M2: { ours: 0.1, ref: 5.0, base: null, baseP95: null }, // void (reference out of band)
  }, METRICS);
  assert.equal(out.metrics.M1.verdict, "fail");
  assert.equal(out.metrics.M2.verdict, "void");
  assert.equal(out.verdict, "void");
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

test("open-breach ratchet uses floor only (no 10% allowance)", () => {
  assert.equal(isOpenBreachExcess(0.256, 0.237, "subMs"), false); // +0.019 < 0.02 floor
  assert.equal(isOpenBreachExcess(0.260, 0.237, "subMs"), true); // +0.023 > floor
  assert.equal(isOpenBreachExcess(0.236, 0.237, "subMs"), false); // improvement
  assert.equal(isOpenBreachExcess(11, null, "subMs"), true); // fail closed
});

test("three sequential +8% PRs fail at the latest at the second (ratchet)", () => {
  // M2: ratioCap 0.54, absolute 0.20, FLOOR subMs 0.02, ref 0.314.
  // Each step the PR median becomes the next base (moving base).
  let base = 0.237;
  const ref = 0.314, baseP95 = 0.24;
  const seq = [];
  for (let i = 0; i < 3; i++) {
    const ours = base * 1.08;
    const out = decideSpeed({ M2: { ours, ref, base, baseP95 } }, METRICS);
    seq.push(out.metrics.M2.verdict);
    base = ours; // moving base for the next PR
  }
  // First +8% stays within floor (0.019 < 0.02) -> open breach; second +8%
  // growth (0.0205) exceeds floor -> fail. So the run fails at the second PR.
  assert.deepEqual(seq.slice(0, 2), ["open breach", "fail"]);
  assert.equal(seq[2], "fail");
});

test("the shipped caps match SZ §8.3", () => {
  assert.deepEqual([METRICS.M1.ratioCap, METRICS.M1.absolute], [0.21, 25]);
  assert.deepEqual([METRICS.M2.ratioCap, METRICS.M2.absolute], [0.54, 0.20]);
  assert.deepEqual([METRICS.M3a.ratioCap, METRICS.M3a.absolute], [0.20, 0.070]);
  assert.deepEqual([METRICS.M1c.ratioCap, METRICS.M1c.absolute, METRICS.M1c.floorRef], [0.50, 3.0, 6.0]);
  assert.equal(METRICS.M1b.absolute, null);
  assert.equal(METRICS.M1d.absolute, null);
});

test("open-breach ratchet pins the ceiling: growth past ceiling + floor fails", () => {
  // M2 fits the shipped caps (ratioCap 0.54, absolute 0.20, FLOOR subMs 0.02).
  const ceil = OPEN_BREACH_CEILING.M2 ?? 0.237;
  assert.equal(isOpenBreachExcess(ceil + 0.019, ceil, "subMs", ceil), false); // within the floor
  assert.equal(isOpenBreachExcess(ceil + 0.021, ceil, "subMs", ceil), true); // past the floor
  assert.equal(isOpenBreachExcess(0.236, 0.237, "subMs", ceil), false); // improvement
  // A non-finite ours fails closed, whatever the base or ceiling says.
  for (const bad of [NaN, null, undefined, Infinity, "0.2"]) {
    assert.equal(isOpenBreachExcess(bad, ceil, "subMs", ceil), true, String(bad));
  }
  assert.equal(isOpenBreachExcess(0.25, NaN, "subMs", null), true); // no usable limit
  assert.equal(isOpenBreachExcess(0.30, 0.29, "subMs", ceil), true); // the ceiling governs, not the moved base
});

test("a non-finite ours fails the gate instead of passing open", () => {
  const out = decideSpeed({ M2: { ours: NaN, ref: 0.314, base: 0.237, baseP95: 0.24 } }, METRICS, { M2: 0.237 });
  assert.equal(out.metrics.M2.verdict, "fail");
  assert.equal(out.verdict, "fail");
});

test("three sequential +7% PRs fail at the latest at the second (pinned ceiling)", () => {
  // C3's ratio cap (2.0) is clear and nothing else can fail, so the sequence
  // exercises only the open-breach ratchet: both sides breach (3.0 > 2.0).
  const caps = { C3: { ratioCap: 2.0, absolute: null, floor: "subMs" } };
  const ref = 10, ceiling = 30; // pinned base value when the breach first appeared
  const seq = [];
  let base = 30;
  for (let i = 0; i < 3; i++) {
    const ours = base * 1.07;
    const out = decideSpeed({ C3: { ours, ref, base, baseP95: base + 0.002 } }, caps, { C3: ceiling });
    seq.push(out.metrics.C3.verdict);
    base = ours;
  }
  assert.deepEqual(seq, ["fail", "fail", "fail"]); // each step is +2.1, past the 0.02 floor
  // Unpinned, the moving base lets the same growth through: the compounding the
  // ceiling exists to stop.
  const loose = decideMetric({ ours: 32.1, ref, base: 30 + 2.1 - 0.01, baseP95: 32, cap: caps.C3, ceiling: null });
  assert.equal(loose.verdict, "open breach");
});

test("a +7% step over the floor passes once, the second one over the ceiling fails", () => {
  // Small numbers keep the reference inside the recorded band (not voided).
  // The ratio cap (0.829) sits above both ratios, so only the ratchet judges:
  // 0.237 -> 0.2574 passes; 0.2745 is +0.0375 over the pinned ceiling and fails.
  const caps = { C4: { ratioCap: 0.829, absolute: null, floor: "subMs", recorded: 0.314 } };
  const ref = 0.314, ceiling = 0.237;
  const first = decideSpeed({ C4: { ours: 0.2574, ref, base: 0.237, baseP95: 0.24 } }, caps, { C4: ceiling });
  assert.equal(first.metrics.C4.verdict, "pass");
  const second = decideSpeed({ C4: { ours: 0.2745, ref, base: 0.2574, baseP95: 0.259 } }, caps, { C4: ceiling });
  assert.equal(second.metrics.C4.verdict, "fail");
  assert.equal(second.metrics.C4.checks.regression, true); // the ratchet, not rule (c)
});

test("a two-step ratchet: an open breach first, then a pinned-ceiling fail", () => {
  // M2's shipped caps: ratioCap 0.54, absolute 0.20, FLOOR subMs 0.02, reference
  // 0.314. The ceiling is the base value pinned when the breach first appeared.
  const ceiling = 0.237;
  const ref = 0.314;
  // Step 1: both sides breach the ratio cap and neither regresses, and the PR
  // stays inside the pinned ceiling plus the floor (0.241 <= 0.237 + 0.02).
  const first = decideSpeed({ M2: { ours: 0.241, ref, base: 0.239, baseP95: 0.24 } }, METRICS, { M2: ceiling });
  assert.equal(first.metrics.M2.verdict, "open breach");
  assert.equal(first.metrics.M2.openBreach, true);
  assert.equal(first.verdict, "pass"); // an open breach never fails the job
  assert.equal(first.openBreaches.length, 1);
  // Step 2: the same check, breached again, now past ceiling + floor (0.260).
  const second = decideSpeed({ M2: { ours: 0.26, ref, base: 0.241, baseP95: 0.242 } }, METRICS, { M2: ceiling });
  assert.equal(second.metrics.M2.verdict, "fail");
  assert.equal(second.metrics.M2.openBreach, undefined); // not reported as open
  assert.equal(second.metrics.M2.checks.regression, true); // the ratchet, not rule (c)
  assert.match(second.metrics.M2.reason, /open breach growing/); // the openExcess branch
  assert.match(second.metrics.M2.reason, /pinned ceiling 0\.237 beyond FLOOR\[subMs\]/);
  assert.equal(second.verdict, "fail");
  assert.deepEqual(second.openBreaches, []);
  // The same step under an unpinned ceiling rides the moving base instead, and
  // 0.26 - 0.241 = 0.019 is still inside the floor: proof the ceiling failed it.
  const unpinned = decideSpeed({ M2: { ours: 0.26, ref, base: 0.241, baseP95: 0.242 } }, METRICS);
  assert.equal(unpinned.metrics.M2.verdict, "open breach");
});

test("the open-breach ceiling is exported and pinned per metric", () => {
  assert.deepEqual(Object.keys(OPEN_BREACH_CEILING).sort(), Object.keys(METRICS).sort());
  for (const v of Object.values(OPEN_BREACH_CEILING)) assert.ok(v === null || Number.isFinite(v), String(v));
});
