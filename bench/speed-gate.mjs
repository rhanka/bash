// The three-part speed rule (SZ §8.3) as pure functions. (a) ratio to the reference
// on the runner <= ratio cap; (b) ours <= the absolute target, unconditionally;
// (c) no regression against the base beyond the Annex H rule. Validity is per
// metric: the reference value must sit within 0.6x–1.25x of its recorded value.
export function median(xs) {
  const s = xs.slice().sort((a, b) => a - b);
  const mid = (s.length - 1) / 2;
  return (s[Math.floor(mid)] + s[Math.ceil(mid)]) / 2;
}

/** Nearest-rank p95, like the L2 harness. */
export function p95(xs) {
  const s = xs.slice().sort((a, b) => a - b);
  return s[Math.max(0, Math.ceil(s.length * 0.95) - 1)];
}

const FLOOR = Object.freeze({ subMs: 0.02, ms: 0.5, mem: 1000000 });

/** Annex H / SZ §8.3 regression gate: the median shift must exceed a fixed
 * relative floor max(10% of baseMedian, FLOOR[floor]). The p95-minus-median
 * tail spread is NOT a gate term (it measures tail noise and GC spikes, not a
 * median shift, and would mask real regressions). Fails closed: a missing
 * baseMedian, baseP95 or floor counts as a regression. Equality is not a
 * regression. SZ §8.3: rule (c) judges base-to-PR median growth against the
 * agreed budget; validity bands already pin the reference runner. */
export function isRegression(ours, baseMedian, baseP95, floor) {
  if (!Number.isFinite(baseMedian) || !Number.isFinite(baseP95) || !(floor in FLOOR)) return true;
  const growth = ours - baseMedian;
  if (growth <= 0) return false;
  return growth > Math.max(0.1 * baseMedian, FLOOR[floor]);
}

/** Open-breach ratchet against a PINNED ceiling: the base value recorded in
 * OPEN_BREACH_CEILING when the breach first appeared (a null ceiling falls back
 * to the moving base, so an unpinned breach stays at floor-only growth).
 * Comparing against a moving base lets sequential PRs each grow by less than the
 * measurement floor and compound without bound; a pinned ceiling stops that at
 * the second one. Equality is not an excess. Fails closed on a non-finite
 * `ours` (NaN, null, undefined), a missing fallback base or an unknown floor. */
export function isOpenBreachExcess(ours, base, floor, ceiling = null) {
  if (!Number.isFinite(ours) || !(floor in FLOOR)) return true;
  const limit = Number.isFinite(ceiling) ? ceiling : base;
  if (!Number.isFinite(limit)) return true;
  const growth = ours - limit;
  if (growth <= 0) return false;
  return growth > FLOOR[floor];
}

export function checkValidity(ref, recorded) {
  if (recorded === null || recorded === undefined) return { valid: true, pending: true, reason: "no recorded value yet; G-0 records the baseline" };
  const lo = 0.6 * recorded, hi = 1.25 * recorded;
  return ref >= lo && ref <= hi
    ? { valid: true, pending: false, reason: `reference ${ref} within [${lo}, ${hi}]` }
    : { valid: false, pending: false, reason: `reference ${ref} outside [${lo}, ${hi}]; void run` };
}

/** One metric verdict: pass | fail | open breach | void | provisional | na.
 * Provisional (M1b/M1d before OD14) and na metrics never fail. A void metric
 * voids the run on the caller. An open breach (SZ §8.3: a cap already breached
 * at 1,010 KB) is breached on BOTH the base and the PR with no part-(c)
 * regression: it is listed for G1 to close and does not fail the job. */
export function decideMetric({ ours, ref, base, baseP95, cap, ceiling = null }) {
  if (ours === null || ours === undefined) return { verdict: "na", reason: cap.naReason ?? "not measured in this slice" };
  if (cap.provisional) return { verdict: "provisional", reason: "provisional 0.50x; absolute frozen at G-0 (OD14)" };
  const validity = checkValidity(ref, cap.recorded);
  if (!validity.valid) return { verdict: "void", reason: validity.reason };
  const refEff = Math.max(ref, cap.floorRef ?? 0);
  const ratio = ours / refEff;
  const checks = {
    ratio: ratio <= cap.ratioCap,
    absolute: cap.absolute === null || cap.absolute === undefined ? true : ours <= cap.absolute,
    regression: base === null || base === undefined ? true : !isRegression(ours, base, baseP95, cap.floor),
  };
  const ok = checks.ratio && checks.absolute && checks.regression;
  if (ok) {
    return {
      verdict: "pass", ratio, checks,
      reason: `ratio ${ratio.toFixed(3)} <= ${cap.ratioCap}, ours ${ours} <= ${cap.absolute}, no base regression`,
    };
  }
  const oursRatioBreach = !checks.ratio;
  const oursAbsBreach = !checks.absolute;
  const hasBase = base !== null && base !== undefined;
  const baseRatioBreach = hasBase && Number.isFinite(base) && base / refEff > cap.ratioCap;
  const baseAbsBreach = hasBase && Number.isFinite(base)
    && cap.absolute !== null && cap.absolute !== undefined && base > cap.absolute;
  // Open breach requires the SAME breached check on the base: a PR breaching
  // absolute while the base only breached ratio is a new breach, not open.
  const sameBreach = (!oursRatioBreach || baseRatioBreach) && (!oursAbsBreach || baseAbsBreach);
  const oursCapBreach = oursRatioBreach || oursAbsBreach;
  // Ratchet: an open breach must not grow past the pinned ceiling + FLOOR (no
  // 10% allowance, no moving-base compounding).
  const openExcess = hasBase && oursCapBreach && sameBreach && isOpenBreachExcess(ours, base, cap.floor, ceiling);
  if (oursCapBreach && hasBase && sameBreach && checks.regression && !openExcess) {
    return {
      verdict: "open breach", ratio, checks, openBreach: true,
      reason: `open breach (G1 must close): ours ${ours} and base ${base} breach the cap (ref ${ref}, ratio ${ratio.toFixed(3)} vs ${cap.ratioCap}, absolute ${cap.absolute}), no base regression`,
    };
  }
  if (oursCapBreach && hasBase && sameBreach && openExcess && checks.regression) {
    const limit = Number.isFinite(ceiling) ? `pinned ceiling ${ceiling}` : `base ${base} (ceiling unpinned)`;
    return {
      verdict: "fail", ratio, checks,
      reason: `open breach growing: ours ${ours} exceeds ${limit} beyond FLOOR[${cap.floor}] (floor-only ratchet; no 10% allowance)`,
    };
  }
  return {
    verdict: "fail", ratio, checks,
    reason: `ratio=${ratio.toFixed(3)} (cap ${cap.ratioCap}) absolute=${checks.absolute} regression=${checks.regression}`,
  };
}

/** Whole-table verdict: any fail -> fail; else any void -> void (never a pass);
 * else pass. Open breaches never fail the job; they are listed in
 * `openBreaches` (machine-readable, so a later G1 gate can require it empty).
 * Provisional and na metrics do not affect the verdict. `ceilings` is the
 * OPEN_BREACH_CEILING table (per metric, null = unpinned). */
export function decideSpeed(results, caps, ceilings = {}) {
  const metrics = Object.fromEntries(Object.entries(results).map(([name, r]) =>
    [name, decideMetric({ ...r, cap: caps[name], ceiling: ceilings[name] ?? null })]));
  const openBreaches = Object.entries(results)
    .filter(([name]) => metrics[name].verdict === "open breach")
    .map(([name, r]) => ({
      metric: name, ours: r.ours ?? null, base: r.base ?? null, ref: r.ref ?? null,
      ceiling: ceilings[name] ?? null, ratio: metrics[name].ratio ?? null,
      ratioCap: caps[name].ratioCap, absolute: caps[name].absolute,
    }));
  const verdicts = Object.values(metrics).map((m) => m.verdict);
  // Void before fail: a void reference must trigger the retry loop even when
  // another metric already fails this attempt.
  const verdict = verdicts.includes("void") ? "void" : verdicts.includes("fail") ? "fail" : "pass";
  return { verdict, metrics, openBreaches };
}
