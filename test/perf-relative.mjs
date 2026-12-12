// Relative timing gate: a measured subject is judged against a calibration workload timed in the same
// run (owner decision 12/12). A loaded runner slows both sides, so the ratio survives where an absolute
// millisecond ceiling did not; `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` use it.
//
// Protocol (review r1):
// - The calibration workload is 4 000 dispatch-only commands *separated by `;`*: one `:` per command.
//   `": ".repeat(4000)` would be a single command with 3 999 arguments and would time argument
//   handling instead of dispatch. Every block asserts exit status 0, empty stderr and the expected
//   stdout, so a truncated, refused or limit-exhausted run can never pass as a measurement.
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

/** The calibration workload: `DISPATCHES` dispatch-only commands, with no expansion, variable store,
 * loop, arithmetic, glob or substitution, so it measures command dispatch (which every subject pays)
 * without sharing the mechanism any measured subject optimises. */
export const DISPATCHES = 4000;
export const CALIBRATION = ":; ".repeat(DISPATCHES);

// This is only a 4 000-dispatch workload if every `;` separates two commands and every command is `:`;
// one huge command or a syntax error would silently change what is measured.
const commands = CALIBRATION.split(";").map((c) => c.trim()).filter(Boolean);
assert.equal(commands.length, DISPATCHES);
assert.ok(commands.every((c) => c === ":"));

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
async function block(bash, script, expect, label) {
  const t = performance.now();
  const r = await bash.exec(script);
  const ms = performance.now() - t;
  assert.equal(r.exitCode, 0, `${label}: exit ${r.exitCode}: ${r.stderr}`);
  assert.equal(r.stderr, "", `${label}: unexpected stderr: ${r.stderr}`);
  assert.equal(r.stdout, expect, `${label}: unexpected stdout`);
  return ms;
}

/** One pair of measurements over `ORDER`. Returns both side means and whether the pair is clean. */
async function pair(bash, script, expect) {
  const times = { c: [], s: [] };
  for (const side of ORDER) {
    times[side].push(
      side === "c"
        ? await block(bash, CALIBRATION, "", `calibration (${DISPATCHES} dispatches)`)
        : await block(bash, script, expect, "subject"),
    );
  }
  return { calibration: average(times.c), subject: average(times.s), clean: stable(times.c) && stable(times.s) };
}

/**
 * Measures `script` against the calibration workload: `WARM_UPS` of each side, then up to `ATTEMPTS`
 * pairs of which the first `PAIRS` clean ones are kept. Returns the median pair ratio
 * `subject / calibration` with the median times behind it, the worst clean pair, and how many pairs
 * were replaced.
 */
export async function measure(bash, script, expect) {
  for (let i = 0; i < WARM_UPS; i++) {
    await block(bash, CALIBRATION, "", `calibration (${DISPATCHES} dispatches)`);
    await block(bash, script, expect, "subject");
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
  return {
    ratio: ratios.length ? median(ratios) : Infinity,
    subject: subjects.length ? median(subjects) : 0,
    calibration: calibrations.length ? median(calibrations) : 0,
    worst: ratios.length ? Math.max(...ratios) : Infinity,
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
  assert.equal(got.pairs, PAIRS, `${name}: only ${got.pairs}/${PAIRS} pairs were clean; the machine was too disturbed`);
  assert.ok(
    got.ratio <= ceiling,
    `${name}: ratio ${f(got.ratio)} > ${ceiling} (${f(got.subject)} ms for ${f(got.calibration)} ms of calibration)`,
  );
}
