import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { CALIBRATION, DISPATCHES, assertWithinRatio, measure } from "./perf-relative.mjs";

// The ceilings are ratios against the calibration workload of `perf-relative.mjs`, not milliseconds: a
// loaded runner (27-31 ms medians on GitHub for a 7 ms local gate) slows both sides, so it no longer
// fails the gate without a code regression (owner decision 12/12).
//
// Derived on this branch with this very protocol (3 warm-ups, then 13 clean pairs of eight blocks, gate
// on the median pair ratio) over 18 runs at OS load 33-60 on 32 cores: 6 while the machine was busy,
// 6 with 16 extra CPU hogs, 6 with 8 bursty hogs (102 ms busy / 41 ms idle). Median ratio measured,
// then ceiling = 1.35 x median rounded up to the next 0.01, and the absolute ceiling it replaces:
//   arithmetic 0.95 -> 1.28 (25 ms), parameter ops 0.35 -> 0.48 (35 ms), pattern strip/replace
//   0.16 -> 0.22 (20 ms), brace sequence 0.51 -> 0.69 (25 ms), pathname globstar 0.31 -> 0.42
//   (40 ms), command substitution 0.30 -> 0.40 (50 ms).
// The ratio stayed within 1.22x of its median over those runs (worst deflation 11 %, worst inflation
// 9 %), so each ceiling keeps at least 24 % headroom over the worst ratio measured. A 2x regression
// doubles the ratio, so it would clear the ceiling unless the run read 32 % below its undisturbed
// value; doubling the work of each subject raised its ratio 1.71-1.80x and failed the gate in all
// 8 runs (4 at each loaded condition), by 25-33 %.
const params = 'v="prefix-middle-suffix"; for ((i=0;i<167;i++)); do x=${v:-d}${#v}${v:2:5}${v#pre}${v/mid/X}${v^^}; done; echo $x';
// The subject comes from the environment so that only the three operations are timed.
const big = (n) => ({ env: { big: "ba".repeat(n) } });
const strip = "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}";
const files = {};
for (let d = 0; d < 25; d++) for (let f = 0; f < 20; f++) files[`/tree/d${d}/f${f}.txt`] = "x";

const BENCH = [
  ["arithmetic", "s=0; for ((i=0;i<1000;i++)); do (( s += (i * 3 + 7) ^ (i >> 1) )); done; echo $s", null, 1.28, 25],
  ["parameter ops", params, "prefix-middle-suffix20efix-fix-middle-suffixprefix-Xdle-suffixPREFIX-MIDDLE-SUFFIX\n", 0.48, 35],
  ["pattern strip/replace on 50 KiB", strip, "0 1 51200\n", 0.22, 20, big(25600)],
  ["brace sequence", "x=({1..5000}); echo ${#x[@]}", "5000\n", 0.69, 25],
  ["pathname globstar", "shopt -s globstar; x=(/tree/**/*.txt); echo ${#x[@]}", "500\n", 0.42, 40, { files }],
  ["command substitution", 'for ((i=0;i<200;i++)); do x=$(echo "$i"); done; echo $x', "199\n", 0.4, 50],
];

// The calibration workload is the shared reference of every ceiling below, so its shape is asserted
// here as well: 4 000 commands, each `:`, and a clean run that the shell does not refuse.
test("l4 perf: the calibration workload is 4 000 dispatched commands and exits clean", async () => {
  const r = await new Bash().exec(CALIBRATION);
  assert.equal(r.exitCode, 0);
  assert.equal(r.stderr, "");
  assert.equal(r.stdout, "");
  assert.equal(CALIBRATION.split(";").filter((c) => c.trim() === ":").length, DISPATCHES);
});

for (const [name, script, expect, ceiling, absolute, options] of BENCH) {
  test(`l4 perf: ${name} within ${ceiling}x the calibration workload (${absolute} ms on a quiet machine)`, async () => {
    const bash = new Bash(options);
    const out = expect ?? (await bash.exec(script)).stdout;
    await assertWithinRatio(bash, { name: `l4 ${name}`, script, expect: out, ceiling, absolute });
  });
}

// Both sizes are measured against the calibration workload in the same run, so the growth factor is a
// ratio of two ratios and carries no absolute latency: a busy machine slows both measurements.
test("l4 perf: pattern strip/replace is linear (50 KiB < 8x 10 KiB)", async () => {
  const small = await measure(new Bash(big(5120)), strip, "0 1 10240\n");
  const large = await measure(new Bash(big(25600)), strip, "0 1 51200\n");
  const growth = large.ratio / small.ratio;
  assert.ok(growth < 8, `${growth.toFixed(2)}x (${large.ratio.toFixed(3)} vs ${small.ratio.toFixed(3)})`);
});
