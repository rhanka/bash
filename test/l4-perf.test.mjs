import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { assertWithinRatio, measure } from "./perf-relative.mjs";

// The ceilings are ratios against the calibration workload of `perf-relative.mjs`, not milliseconds: a
// loaded runner (27-31 ms medians on GitHub for a 7 ms local gate) slows both sides, so it no longer
// fails the gate without a code regression (owner decision 12/12).
//
// Derived on main with this very protocol (13 interleaved samples after 3 warm-ups, ratio of the least
// disturbed samples of each side) over 16 runs at load 33-40. Median ratio measured, then
// ceiling = 1.5 x median rounded up to the next 0.05, and the absolute ceiling the ratio replaces:
//   arithmetic 2.98 -> 4.5 (25 ms), parameter ops 1.01 -> 1.55 (35 ms), pattern strip/replace
//   0.45 -> 0.7 (20 ms), brace sequence 1.57 -> 2.4 (25 ms), pathname globstar 0.95 -> 1.45 (40 ms),
//   command substitution 0.84 -> 1.3 (50 ms).
// The measured ratio stayed within 20 % of its median across those runs, while a 2x regression of a
// subject lifts it to 2x the median, at least 28 % over the ceiling.
const params = 'v="prefix-middle-suffix"; for ((i=0;i<167;i++)); do x=${v:-d}${#v}${v:2:5}${v#pre}${v/mid/X}${v^^}; done; echo $x';
// The subject comes from the environment so that only the three operations are timed.
const big = (n) => ({ env: { big: "ba".repeat(n) } });
const strip = "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}";
const files = {};
for (let d = 0; d < 25; d++) for (let f = 0; f < 20; f++) files[`/tree/d${d}/f${f}.txt`] = "x";

const BENCH = [
  ["arithmetic", "s=0; for ((i=0;i<1000;i++)); do (( s += (i * 3 + 7) ^ (i >> 1) )); done; echo $s", null, 4.5, 25],
  ["parameter ops", params, "prefix-middle-suffix20efix-fix-middle-suffixprefix-Xdle-suffixPREFIX-MIDDLE-SUFFIX\n", 1.55, 35],
  ["pattern strip/replace on 50 KiB", strip, "0 1 51200\n", 0.7, 20, big(25600)],
  ["brace sequence", "x=({1..5000}); echo ${#x[@]}", "5000\n", 2.4, 25],
  ["pathname globstar", "shopt -s globstar; x=(/tree/**/*.txt); echo ${#x[@]}", "500\n", 1.45, 40, { files }],
  ["command substitution", 'for ((i=0;i<200;i++)); do x=$(echo "$i"); done; echo $x', "199\n", 1.3, 50],
];

for (const [name, script, expect, ceiling, absolute, options] of BENCH) {
  test(`l4 perf: ${name} within ${ceiling}x the calibration workload (${absolute} ms on a quiet machine)`, async () => {
    const bash = new Bash(options);
    const out = expect ?? (await bash.exec(script)).stdout;
    await assertWithinRatio(bash, { name: `l4 ${name}`, script, expect: out, ceiling, absolute });
  });
}

test("l4 perf: pattern strip/replace is linear (50 KiB < 8x 10 KiB)", async () => {
  const small = (await measure(new Bash(big(5120)), strip, "0 1 10240\n")).subject;
  const large = (await measure(new Bash(big(25600)), strip, "0 1 51200\n")).subject;
  assert.ok(large < 8 * Math.max(small, 1), `${large.toFixed(2)} ms vs ${small.toFixed(2)} ms`);
});
