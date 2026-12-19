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

/** Relative p95-minus-median spread of one run's samples: the measured runner
 * noise of that run. Null when the samples cannot give one (not an array, empty,
 * non-positive or non-finite median), never zero by default. */
export function relSpread(xs) {
  if (!Array.isArray(xs) || xs.length === 0) return null;
  const m = median(xs);
  if (!Number.isFinite(m) || m <= 0) return null;
  const s = (p95(xs) - m) / m;
  return Number.isFinite(s) && s >= 0 ? s : null;
}

/** Fixed relative floor of the breach-row noise margin: even with quiet samples
 * a breach-row regression must exceed 5 % of the comparison limit. */
export const NOISE_FLOOR_REL = 0.05;

/** Fixed relative CEILING of the breach-row noise margin: a very noisy run can
 * never excuse a regression larger than 10 % of the comparison limit, so
 * margin = min(NOISE_CEILING_REL, max(NOISE_FLOOR_REL, spreads)). A regression
 * above the ceiling always fails, whatever the measured spread. */
export const NOISE_CEILING_REL = 0.10;

/** Relative noise margin of a base-vs-PR comparison, bounded both ways:
 * min(NOISE_CEILING_REL, max(NOISE_FLOOR_REL, the larger of the two runs'
 * relative sample spread)) — margin = min(ceiling, max(floor, spread)).
 * Missing spreads degrade to the fixed floor, never to zero; an arbitrarily
 * noisy run is clamped to the fixed ceiling, never unbounded. */
export function noiseMarginRel(baseSpread = null, oursSpread = null) {
  const spreads = [baseSpread, oursSpread].filter(Number.isFinite);
  return Math.min(NOISE_CEILING_REL, Math.max(NOISE_FLOOR_REL, ...spreads));
}

/** True when a measured spread exceeds NOISE_CEILING_REL, i.e. noiseMarginRel
 * returned the ceiling because of the clamp. Stated in the reason output so
 * a clamped margin is visible, never silent. */
export function marginClamped(baseSpread = null, oursSpread = null) {
  return [baseSpread, oursSpread].some((s) => Number.isFinite(s) && s > NOISE_CEILING_REL);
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
 * `ours` (NaN, null, undefined), a missing fallback base or an unknown floor.
 * Noise-robust (Annex H runner noise): the excess must exceed the noise margin
 * max(FLOOR[floor], marginRel * limit), where marginRel is the bounded noise
 * margin min(10 % ceiling, max(5 % floor, the larger of the two runs' relative
 * p95-median sample spread)) — a pure timing delta inside the measured spread
 * is not a regression, but a noisy run cannot push the margin past the 10 %
 * ceiling, so a regression above it always fails. */
export function isOpenBreachExcess(ours, base, floor, ceiling = null, baseSpread = null, oursSpread = null) {
  if (!Number.isFinite(ours) || !(floor in FLOOR)) return true;
  const limit = Number.isFinite(ceiling) ? ceiling : base;
  if (!Number.isFinite(limit)) return true;
  const growth = ours - limit;
  if (growth <= 0) return false;
  return growth > Math.max(FLOOR[floor], noiseMarginRel(baseSpread, oursSpread) * limit);
}

export function checkValidity(ref, recorded) {
  if (recorded === null || recorded === undefined) return { valid: true, pending: true, reason: "no recorded value yet; G-0 records the baseline" };
  const lo = 0.6 * recorded, hi = 1.25 * recorded;
  return ref >= lo && ref <= hi
    ? { valid: true, pending: false, reason: `reference ${ref} within [${lo}, ${hi}]` }
    : { valid: false, pending: false, reason: `reference ${ref} outside [${lo}, ${hi}]; void run` };
}

/** One metric verdict: pass | fail | open breach | noise | void | provisional | na.
 * Provisional (M1b/M1d before OD14) and na metrics never fail. A void metric
 * voids the run on the caller. An open breach (SZ §8.3: a cap already breached
 * at 1,010 KB) is breached on BOTH the base and the PR with no part-(c)
 * regression: it is listed for G1 to close and does not fail the job.
 * Runner-noise rules on a breach row (the row breaches a cap on the PR side):
 *  (a) `identical` — the shipped kernel artifacts (kernel.core.wasm + the JS host
 *      files) are byte-identical between base and PR — then any base-vs-PR
 *      timing delta is pure runner noise: a same-breach row stays an open
 *      breach and a PR-side-only breach is reported as `noise`; neither fails.
 *  (b) otherwise a breach-row regression (vs the pinned ceiling, or the moving
 *      base when unpinned) must exceed the noise margin
 *      max(FLOOR[floor], noiseMarginRel(baseSpread, oursSpread) * limit), stated
 *      in the reason; smaller deltas stay open breaches. noiseMarginRel is
 *      bounded: min(10 % ceiling, max(5 % floor, the two spreads)), so a
 *      regression above the 10 % ceiling always fails whatever the spread.
 *      Every cap vs just-bash (ratioCap, absolute, FLOOR, ceiling) is unchanged. */
export function decideMetric({ ours, ref, base, baseP95, cap, ceiling = null, identical = false, baseSpread = null, oursSpread = null }) {
  if (ours === null || ours === undefined) return { verdict: "na", reason: cap.naReason ?? "not measured in this slice" };
  if (cap.provisional) return { verdict: "provisional", reason: "provisional 0.50x; absolute frozen at G-0 (OD14)" };
  const validity = checkValidity(ref, cap.recorded);
  if (!validity.valid) return { verdict: "void", reason: validity.reason };
  const refEff = Math.max(ref, cap.floorRef ?? 0);
  const ratio = ours / refEff;
  const hasBase = base !== null && base !== undefined;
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
  const finiteBase = hasBase && Number.isFinite(base);
  const baseRatioBreach = finiteBase && base / refEff > cap.ratioCap;
  const baseAbsBreach = finiteBase
    && cap.absolute !== null && cap.absolute !== undefined && base > cap.absolute;
  // Open breach requires the SAME breached check on the base: a PR breaching
  // absolute while the base only breached ratio is a new breach, not open.
  const sameBreach = (!oursRatioBreach || baseRatioBreach) && (!oursAbsBreach || baseAbsBreach);
  const oursCapBreach = oursRatioBreach || oursAbsBreach;
  const marginRel = noiseMarginRel(baseSpread, oursSpread);
  const fmtPct = (x) => Number.isFinite(x) ? `${(x * 100).toFixed(1)}%` : "n/a";
  // Stated when the clamp binds, so a margin pinned at the ceiling is visible.
  const clampNote = marginClamped(baseSpread, oursSpread)
    ? `, clamped to the ${fmtPct(NOISE_CEILING_REL)} ceiling` : "";
  // Deterministic reason numbers (float artifacts like 1.0176000000000002 trimmed).
  const num = (x) => Number.isFinite(x) ? String(Math.round(x * 1e6) / 1e6) : String(x);
  if (oursCapBreach && finiteBase) {
    const limit = Number.isFinite(ceiling) ? ceiling : base;
    const growth = ours - limit;
    const limitDesc = Number.isFinite(ceiling) ? `pinned ceiling ${ceiling}` : `base ${base} (ceiling unpinned)`;
    const margin = cap.floor in FLOOR ? Math.max(FLOOR[cap.floor], marginRel * limit) : Infinity;
    const excess = isOpenBreachExcess(ours, base, cap.floor, ceiling, baseSpread, oursSpread);
    if (identical) {
      // Rule (a): byte-identical shipped artifacts, so the base-vs-PR delta is
      // pure runner noise; a breach row cannot fail on it.
      const noise = { identical: true, marginRel, limit, growth };
      if (sameBreach) {
        return {
          verdict: "open breach", ratio, checks, openBreach: true, noise,
          reason: `open breach (G1 must close) reported as noise: shipped artifacts byte-identical to base, delta ${num(growth)} vs ${limitDesc} is runner noise (margin ${fmtPct(marginRel)}); ours ${ours} and base ${base} breach the cap (ref ${ref}, ratio ${ratio.toFixed(3)} vs ${cap.ratioCap}, absolute ${cap.absolute})`,
        };
      }
      return {
        verdict: "noise", ratio, checks, noise,
        reason: `noise: shipped artifacts byte-identical to base, ours ${ours} over the cap (ref ${ref}, ratio ${ratio.toFixed(3)} vs ${cap.ratioCap}, absolute ${cap.absolute}) with base ${base} is a pure timing delta (margin ${fmtPct(marginRel)}); never a fail`,
      };
    }
    if (sameBreach) {
      // Rule (b): the breach-row regression must exceed the noise margin.
      if (excess) {
        return {
          verdict: "fail", ratio, checks, noise: { marginRel, limit, growth, margin },
          reason: `open breach growing: ours ${ours} exceeds ${limitDesc} by ${num(growth)}, beyond the noise margin ${num(margin)} = max(FLOOR[${cap.floor}], ${fmtPct(marginRel)} of ${limit}) (spreads: base ${fmtPct(baseSpread)}, ours ${fmtPct(oursSpread)}${clampNote})`,
        };
      }
      return {
        verdict: "open breach", ratio, checks, openBreach: true, noise: { marginRel, limit, growth, margin },
        reason: `open breach (G1 must close): ours ${ours} and base ${base} breach the cap (ref ${ref}, ratio ${ratio.toFixed(3)} vs ${cap.ratioCap}, absolute ${cap.absolute}), growth ${num(growth)} within the noise margin ${num(margin)} (${fmtPct(marginRel)} of ${limit}, FLOOR[${cap.floor}] ${FLOOR[cap.floor] ?? "n/a"}${clampNote})`,
      };
    }
  }
  return {
    verdict: "fail", ratio, checks,
    reason: `ratio=${ratio.toFixed(3)} (cap ${cap.ratioCap}) absolute=${checks.absolute} regression=${checks.regression}`,
  };
}

/** Whole-table verdict: any fail -> fail; else any void -> void (never a pass);
 * else pass. Open breaches never fail the job; they are listed in
 * `openBreaches` (machine-readable, so a later G1 gate can require it empty).
 * Noise rows (rule (a): byte-identical shipped artifacts, pure timing delta)
 * likewise never fail and are listed in `noise`. Provisional and na metrics do
 * not affect the verdict. `ceilings` is the OPEN_BREACH_CEILING table (per
 * metric, null = unpinned). */
export function decideSpeed(results, caps, ceilings = {}) {
  const metrics = Object.fromEntries(Object.entries(results).map(([name, r]) =>
    [name, decideMetric({ ...r, cap: caps[name], ceiling: ceilings[name] ?? null })]));
  const openBreaches = Object.entries(results)
    .filter(([name]) => metrics[name].verdict === "open breach")
    .map(([name, r]) => ({
      metric: name, ours: r.ours ?? null, base: r.base ?? null, ref: r.ref ?? null,
      ceiling: ceilings[name] ?? null, ratio: metrics[name].ratio ?? null,
      ratioCap: caps[name].ratioCap, absolute: caps[name].absolute,
      noiseMarginRel: metrics[name].noise?.marginRel ?? null,
    }));
  const noise = Object.entries(results)
    .filter(([name]) => metrics[name].verdict === "noise")
    .map(([name, r]) => ({
      metric: name, ours: r.ours ?? null, base: r.base ?? null, ref: r.ref ?? null,
      ceiling: ceilings[name] ?? null, ratio: metrics[name].ratio ?? null,
      ratioCap: caps[name].ratioCap, absolute: caps[name].absolute,
      marginRel: metrics[name].noise?.marginRel ?? null,
    }));
  const verdicts = Object.values(metrics).map((m) => m.verdict);
  // Void before fail: a void reference must trigger the retry loop even when
  // another metric already fails this attempt.
  const verdict = verdicts.includes("void") ? "void" : verdicts.includes("fail") ? "fail" : "pass";
  return { verdict, metrics, openBreaches, noise };
}

/** Per-workload construct gate (owner decision 12/12: the CI gate compares @sentropic/bash with
 * just-bash on the same runner, never with an absolute latency or a JavaScript calibration).
 * `ceiling` is ours/just-bash for that workload, derived locally from main times PERF_MARGIN.
 * Fails closed: a missing or non-finite median on either side, a non-positive reference median
 * (nothing to divide by) or a missing ceiling is a failure, never a pass by default. */
export function decideWorkload({ id, ours, ref, ceiling }) {
  if (!Number.isFinite(ours) || !Number.isFinite(ref) || ref <= 0 || !Number.isFinite(ceiling)) {
    return { id, ours: ours ?? null, ref: ref ?? null, ceiling: ceiling ?? null, verdict: "fail",
      reason: "no usable measurement (fails closed: a workload without two medians and a ceiling cannot pass)" };
  }
  const ratio = ours / ref;
  const pass = ratio <= ceiling;
  return { id, ours, ref, ceiling, ratio, verdict: pass ? "pass" : "fail",
    reason: pass ? `ratio ${ratio.toFixed(3)} <= ${ceiling}` : `ratio ${ratio.toFixed(3)} > ${ceiling} (ours ${ours} ms, just-bash ${ref} ms)` };
}

/** Whole construct table: fail when any workload fails, with the failing ids. */
export function decideWorkloads(rows) {
  const decided = rows.map(decideWorkload);
  const failures = decided.filter((r) => r.verdict !== "pass").map((r) => r.id);
  return { verdict: failures.length === 0 ? "pass" : "fail", rows: decided, failures };
}

/** L4 linearity: the large input's median must stay under `cap` times the small one's. Both medians
 * come from the same engine in the same run, so the cap carries no absolute latency. Fails closed
 * on a missing median or a non-positive small median. */
export function decideGrowth({ small, large, cap }) {
  if (!Number.isFinite(small) || !Number.isFinite(large) || !Number.isFinite(cap) || small <= 0) {
    return { growth: null, verdict: "fail", reason: "no usable medians (fails closed)" };
  }
  const growth = large / small;
  return { growth, cap, verdict: growth < cap ? "pass" : "fail",
    reason: growth < cap ? `${growth.toFixed(2)}x < ${cap}x` : `${growth.toFixed(2)}x >= ${cap}x (large ${large} ms, small ${small} ms)` };
}
