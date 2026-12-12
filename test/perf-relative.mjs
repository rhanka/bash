// Relative timing gate: the subject is judged against a calibration workload measured in the same run
// (owner decision 12/12). A loaded runner slows both sides, so the ratio survives where an absolute
// millisecond ceiling did not; `test/l4-perf.test.mjs` and `test/l5-perf.test.mjs` use it.
import assert from "node:assert/strict";

/**
 * The calibration workload: 4 000 dispatch-only commands. Executing `:` is the cheapest kernel
 * operation, and the script has no expansion, no variable store, no loop, no arithmetic, no glob and
 * no substitution, so it measures command dispatch (which every subject pays) without sharing the
 * mechanism any measured subject optimises.
 */
export const CALIBRATION = ": ".repeat(4000);
const WARM_UPS = 3;
const PAIRS = 13;
const ROUNDS = 4;

const least = (xs) => Math.min(...xs);
const median = (xs) => xs.slice().sort((a, b) => a - b)[xs.length >> 1];

/** One timed run; the expectation is checked after the clock has stopped, as the L4/L5 gates did. */
async function sample(bash, script, expect) {
  const t = performance.now();
  const r = await bash.exec(script);
  const ms = performance.now() - t;
  assert.equal(r.stdout, expect, script);
  return ms;
}

/**
 * Least disturbed subject time over least disturbed calibration time. The samples are interleaved one
 * for one, and interference from another process can only add wall-clock time, so the smallest sample
 * of each side estimates its undisturbed cost: the ratio then holds on a busy machine as it does on a
 * quiet one, while a slower path lifts every sample.
 */
export async function measure(bash, script, expect) {
  for (let i = 0; i < WARM_UPS; i++) {
    await sample(bash, CALIBRATION, "");
    await sample(bash, script, expect);
  }
  const calibration = [];
  const subject = [];
  for (let i = 0; i < PAIRS; i++) {
    calibration.push(await sample(bash, CALIBRATION, ""));
    subject.push(await sample(bash, script, expect));
  }
  return { ratio: least(subject) / least(calibration), subject: least(subject), calibration: least(calibration), median: median(subject) };
}

/**
 * Asserts that `script` costs at most `ceiling` times the calibration workload. A failing round is
 * retried up to `ROUNDS` times and the best ratio decides, so one disturbed sample set cannot fail a
 * loaded runner; a real regression lifts every round. The times and the absolute ceiling the ratio
 * replaces are printed for information.
 */
export async function assertWithinRatio(bash, { name, script, expect, ceiling, absolute }) {
  let best;
  for (let round = 0; round < ROUNDS; round++) {
    const got = await measure(bash, script, expect);
    if (!best || got.ratio < best.ratio) best = got;
    if (best.ratio <= ceiling) break;
  }
  const f = (x) => x.toFixed(2);
  console.log(`# perf ${name}: ${f(best.subject)} ms / ${f(best.calibration)} ms calibration = ratio ${f(best.ratio)} <= ${ceiling} (median ${f(best.median)} ms, ${absolute} ms absolute ceiling on a quiet machine)`);
  assert.ok(
    best.ratio <= ceiling,
    `${name}: ratio ${f(best.ratio)} > ${ceiling} (${f(best.subject)} ms for ${f(best.calibration)} ms of calibration)`,
  );
}
