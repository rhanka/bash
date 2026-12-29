export const BUDGETS = {
  installedRepeat: { jq: 3, yq: 3 },
  compiledFreshStore: { jq: 5, yq: 5 },
  warmHttpNewRealm: { jq: 20, yq: 25 },
  cold4g: { jq: 250, yq: 330 },
};
export const RUN_COUNT = 3;
export const SAMPLE_COUNT = 30;

/** Seed selects the first arm. Alternate it on every subsequent pair. */
export function pairOrder(count, seed) {
  if (!Number.isSafeInteger(count) || count < 0 || !Number.isSafeInteger(seed)) {
    throw new TypeError("Expected a nonnegative pair count and an integer seed");
  }
  // First draw of Mulberry32, with the seed reduced to 32 bits.
  let value = ((seed | 0) + 0x6d2b79f5) | 0;
  value = Math.imul(value ^ (value >>> 15), value | 1);
  value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
  const firstArm = (value ^ (value >>> 14)) >>> 31;
  return Array.from({ length: count }, (_, index) => ({
    index,
    first: (index + firstArm) % 2 === 0 ? "control" : "pilot",
  }));
}

function sortedSamples(samples) {
  if (!Array.isArray(samples) || samples.length === 0) {
    throw new TypeError("Expected a nonempty array of samples");
  }
  for (const sample of samples) {
    if (!Number.isFinite(sample) || sample < 0) {
      throw new TypeError("Expected finite, nonnegative samples");
    }
  }
  return [...samples].sort((left, right) => left - right);
}

function rank(sorted, p) {
  return sorted[Math.ceil(p * sorted.length) - 1];
}

export function nearestRank(samples, p) {
  if (!Number.isFinite(p) || p <= 0 || p > 1) throw new RangeError("Expected 0 < p <= 1");
  return rank(sortedSamples(samples), p);
}

export function summarizeCohort(samples) {
  const sorted = sortedSamples(samples);
  return { n: sorted.length, p50: rank(sorted, 0.5), p95: rank(sorted, 0.95),
    min: sorted[0], max: sorted.at(-1) };
}

function checkCohort(cohort, budget, label, failures) {
  const summary = {};
  for (const arm of ["control", "pilot"]) {
    const samples = cohort?.[arm];
    if (!Array.isArray(samples) || samples.length !== SAMPLE_COUNT) {
      failures.push(`${label} ${arm} must have ${SAMPLE_COUNT} samples`);
      continue;
    }
    try {
      summary[arm] = summarizeCohort(samples);
    } catch (error) {
      failures.push(`${label} ${arm}: ${error.message}`);
    }
  }
  if (summary.control && summary.pilot) {
    summary.incrementalP95Ms = summary.pilot.p95 - summary.control.p95;
    if (summary.incrementalP95Ms > budget) {
      failures.push(`${label} incremental p95 ${summary.incrementalP95Ms} ms exceeds ${budget} ms`);
    }
  }
  return summary;
}

function checkValue(sizes, label, failures) {
  const summary = {};
  for (const [encoding, minSavings, maxGrowth] of [["gzip", 100_000, 20_000], ["brotli", 75_000, 18_000]]) {
    const control = sizes?.control?.[encoding];
    const pilot = sizes?.pilot?.[encoding];
    if (![control, pilot].every((size) =>
      Number.isSafeInteger(size?.eagerBytes) && size.eagerBytes >= 0 &&
      Number.isSafeInteger(size.totalBytes) && size.totalBytes >= size.eagerBytes)) {
      failures.push(`${label} requires valid ${encoding} eager and total graph bytes for both builds`);
      continue;
    }
    const eagerSavings = control.eagerBytes - pilot.eagerBytes;
    const graphGrowth = pilot.totalBytes - control.totalBytes;
    summary[encoding] = { eagerSavings, graphGrowth };
    if (eagerSavings < minSavings) {
      failures.push(`${label} ${encoding} eager savings ${eagerSavings} B are below ${minSavings} B`);
    }
    if (graphGrowth > maxGrowth) {
      failures.push(`${label} ${encoding} graph growth ${graphGrowth} B exceeds ${maxGrowth} B`);
    }
  }
  return summary;
}

/** Evaluate recorded Chromium runs. Latencies are in milliseconds and graph sizes are in bytes. */
export function evaluatePilotGate(evidence) {
  const failures = [];
  const summary = { runs: [] };
  if (evidence?.error) failures.push(`Pilot collection failed: ${evidence.error}`);
  for (const key of ["browserVersion", "buildSha"]) {
    const value = evidence?.[key];
    if (typeof value !== "string" || !value.trim()) failures.push(`Missing ${key}`);
    else summary[key] = value;
  }
  if (!Number.isSafeInteger(evidence?.seed)) failures.push("Expected an integer seed");
  else summary.seed = evidence.seed;
  if (evidence?.engine !== "chromium") failures.push("Expected the Chromium engine");
  if (evidence?.instrumentationAbsent !== true) failures.push("Expected instrumentationAbsent to be true");
  if (evidence?.defaultReleaseUnchanged !== true) failures.push("Expected defaultReleaseUnchanged to be true");
  const runs = evidence?.runs;
  if (!Array.isArray(runs) || runs.length !== RUN_COUNT) failures.push(`Expected exactly ${RUN_COUNT} runs`);
  if (Array.isArray(runs)) {
    for (const [index, run] of runs.entries()) {
      const label = `Run ${index + 1}`;
      const failureCount = failures.length;
      if (run?.error) failures.push(`${label} collection failed: ${run.error}`);
      for (const key of ["skippedWorkers", "timeouts", "nonzeroSubprocesses"]) {
        if (run?.[key] !== 0) failures.push(`${label} requires zero ${key}`);
      }
      for (const key of ["validControl", "oracleMatches"]) {
        if (run?.[key] !== true) failures.push(`${label} requires ${key} to be true`);
      }
      const cohorts = {};
      for (const [name, commands] of Object.entries(BUDGETS)) {
        cohorts[name] = {};
        for (const [command, budget] of Object.entries(commands)) {
          cohorts[name][command] = checkCohort(run?.cohorts?.[name]?.[command], budget,
            `${label} ${name} ${command}`, failures);
        }
      }
      const value = checkValue(run?.sizes, label, failures);
      const sizes = Object.fromEntries(Object.keys(value).map((encoding) =>
        [encoding, { control: run.sizes.control[encoding], pilot: run.sizes.pilot[encoding] }]));
      summary.runs.push({ pass: failures.length === failureCount, cohorts, value, sizes });
    }
  }
  return { pass: failures.length === 0, failures, summary };
}
