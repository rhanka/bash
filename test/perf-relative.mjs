// Relative timing gate: a measured subject is judged against a calibration workload timed in the same
// run (owner decision 12/12). The calibration runs in JavaScript and shares no kernel code with
// the subjects, so a slowdown in shared kernel infrastructure raises the ratio.
//
// Every subject block checks exit status, stderr and stdout after timing.
// - Samples come in pairs of eight blocks: the two ABBA layouts back to back, so each side is measured
//   four times, twice in the inner slot and twice in the outer one, and both sides are centred on the
//   same interval. A load ramp cancels, and no slot is systematically slower than another: a single
//   ABBA layout puts one side in both outer slots and reads it ~6 % slower on a busy machine, which
//   made the median jump between two clusters instead of estimating one number.
// - The pair ratio is the estimator and the median over the clean pairs is the gate, never a minimum.
//   A pair is discarded when one side's four samples span more than `SPREAD`, a criterion that never
//   looks at the ratio; the run fails instead of passing when it cannot collect `PAIRS` clean pairs.
//   There is no best-of-N retry: a real regression lifts every pair, so selecting a passing round could
//   only conceal it.
import assert from "node:assert/strict";

/** Fixed CPU workload with a loop-carried 32-bit checksum checked outside the timed interval. */
function calibrationBlock() {
  let checksum = 1;
  const t = performance.now();
  for (let i = 0; i < 4_000_000; i++) {
    checksum = Math.imul(checksum ^ i, 0x01000193);
  }
  const ms = performance.now() - t;
  assert.equal(checksum, -135893759, "calibration checksum");
  return ms;
}

const WARM_UPS = 3;
const PAIRS = 13;
const ATTEMPTS = 40; // 13 clean pairs, at most 27 pairs replaced when the machine is disturbed
const SPREAD = 2.5; // a side whose samples exceed this ratio marks the pair contaminated

/** `c s s c` then `s c c s`: each side four times, two inner slots and two outer ones, centred. */
const ORDER = ["c", "s", "s", "c", "s", "c", "c", "s"];

const average = (xs) => xs.reduce((a, b) => a + b, 0) / xs.length;
const median = (xs) => xs.slice().sort((a, b) => a - b)[xs.length >> 1];
/** A side is stable when its samples span at most `SPREAD`; otherwise a transient hit the pair. */
const stable = (xs) => Math.max(...xs) <= SPREAD * Math.min(...xs);

/** One timed block; the result is checked after the clock has stopped, so a failed run never counts. */
async function subjectBlock(bash, script, expect) {
  const t = performance.now();
  const r = await bash.exec(script);
  const ms = performance.now() - t;
  assert.equal(r.exitCode, 0, `subject: exit ${r.exitCode}: ${r.stderr}`);
  assert.equal(r.stderr, "", `subject: unexpected stderr: ${r.stderr}`);
  assert.equal(r.stdout, expect, "subject: unexpected stdout");
  return ms;
}

/** One pair of measurements over `ORDER`. Returns both side means and whether the pair is clean. */
async function pair(bash, script, expect) {
  const times = { c: [], s: [] };
  for (const side of ORDER) {
    times[side].push(side === "c" ? calibrationBlock() : await subjectBlock(bash, script, expect));
  }
  return { calibration: average(times.c), subject: average(times.s), clean: stable(times.c) && stable(times.s) };
}

/**
 * Measures `script` against the calibration workload: `WARM_UPS` of each side, then up to `ATTEMPTS`
 * pairs of which the first `PAIRS` clean ones are kept. Returns the median pair ratio
 * `subject / calibration` with the median times behind it, the worst clean pair, and how many pairs
 * were replaced. Throws if the attempt budget runs out before all clean pairs are collected.
 */
export async function measure(bash, script, expect) {
  for (let i = 0; i < WARM_UPS; i++) {
    calibrationBlock();
    await subjectBlock(bash, script, expect);
  }
  const ratios = [];
  const subjects = [];
  const calibrations = [];
  let attempts = 0;
  while (attempts < ATTEMPTS && ratios.length < PAIRS) {
    const got = await pair(bash, script, expect);
    attempts++;
    if (!got.clean) continue;
    ratios.push(got.subject / got.calibration);
    subjects.push(got.subject);
    calibrations.push(got.calibration);
  }
  assert.equal(ratios.length, PAIRS, `only ${ratios.length}/${PAIRS} pairs were clean after ${attempts} attempts`);
  return {
    ratio: median(ratios),
    subject: median(subjects),
    calibration: median(calibrations),
    worst: Math.max(...ratios),
    pairs: ratios.length,
    replaced: attempts - ratios.length,
  };
}

/**
 * Asserts that `script` costs at most `ceiling` calibration blocks. The times, the ratio, the ceiling,
 * the former absolute ceiling and the number of replaced pairs are printed for information.
 */
export async function assertWithinRatio(bash, { name, script, expect, ceiling, absolute }) {
  const got = await measure(bash, script, expect);
  const f = (x) => x.toFixed(3);
  console.log(
    `# perf ${name}: ${f(got.subject)} ms / ${f(got.calibration)} ms calibration = ratio ${f(got.ratio)} <= ${ceiling} ` +
      `(worst clean pair ${f(got.worst)}, ${got.pairs} pairs, ${got.replaced} replaced, ` +
      `${absolute} ms absolute ceiling on a quiet machine)`,
  );
  assert.ok(
    got.ratio <= ceiling,
    `${name}: ratio ${f(got.ratio)} > ${ceiling} (${f(got.subject)} ms for ${f(got.calibration)} ms of calibration)`,
  );
}
