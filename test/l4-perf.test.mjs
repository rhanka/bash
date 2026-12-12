import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { assertWithinRatio, measure } from "./perf-relative.mjs";

// Each ceiling is 1.7 times the higher median ratio from two local runs, rounded up to 0.01:
// GitHub runners measured 1.37-1.47x the local ratios, and a real 2x regression still exceeds 1.7x.
const params = 'v="prefix-middle-suffix"; for ((i=0;i<167;i++)); do x=${v:-d}${#v}${v:2:5}${v#pre}${v/mid/X}${v^^}; done; echo $x';
// The subject comes from the environment so that only the three operations are timed.
const big = (n) => ({ env: { big: "ba".repeat(n) } });
const strip = "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}";
const files = {};
for (let d = 0; d < 25; d++) for (let f = 0; f < 20; f++) files[`/tree/d${d}/f${f}.txt`] = "x";

const BENCH = [
  ["arithmetic", "s=0; for ((i=0;i<1000;i++)); do (( s += (i * 3 + 7) ^ (i >> 1) )); done; echo $s", null, 3.03, 25],
  ["parameter ops", params, "prefix-middle-suffix20efix-fix-middle-suffixprefix-Xdle-suffixPREFIX-MIDDLE-SUFFIX\n", 1.06, 35],
  ["pattern strip/replace on 50 KiB", strip, "0 1 51200\n", 0.52, 20, big(25600)],
  ["brace sequence", "x=({1..5000}); echo ${#x[@]}", "5000\n", 1.68, 25],
  ["pathname globstar", "shopt -s globstar; x=(/tree/**/*.txt); echo ${#x[@]}", "500\n", 1.11, 40, { files }],
  ["command substitution", 'for ((i=0;i<200;i++)); do x=$(echo "$i"); done; echo $x', "199\n", 0.94, 50],
];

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
