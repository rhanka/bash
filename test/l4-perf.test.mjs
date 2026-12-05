import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

/** Median wall-clock time of 5 runs after 3 warm-up runs, on one release Bash. */
async function median(bash, script, expect) {
  for (let i = 0; i < 3; i++) assert.equal((await bash.exec(script)).stdout, expect, script);
  const times = [];
  for (let i = 0; i < 5; i++) {
    const t = performance.now();
    const r = await bash.exec(script);
    times.push(performance.now() - t);
    assert.equal(r.stdout, expect, script);
  }
  return times.sort((a, b) => a - b)[2];
}

const params = 'v="prefix-middle-suffix"; for ((i=0;i<167;i++)); do x=${v:-d}${#v}${v:2:5}${v#pre}${v/mid/X}${v^^}; done; echo $x';
// The subject comes from the environment so that only the three operations are timed.
const big = (n) => ({ env: { big: "ba".repeat(n) } });
const strip = "a=${big##*a}; b=${big%%a*}; c=${big//ab/XY}; echo ${#a} ${#b} ${#c}";
const files = {};
for (let d = 0; d < 25; d++) for (let f = 0; f < 20; f++) files[`/tree/d${d}/f${f}.txt`] = "x";

const BENCH = [
  ["arithmetic", "s=0; for ((i=0;i<1000;i++)); do (( s += (i * 3 + 7) ^ (i >> 1) )); done; echo $s", null, 25],
  ["parameter ops", params, "prefix-middle-suffix20efix-fix-middle-suffixprefix-Xdle-suffixPREFIX-MIDDLE-SUFFIX\n", 35],
  ["pattern strip/replace on 50 KiB", strip, "0 1 51200\n", 20, big(25600)],
  ["brace sequence", "x=({1..5000}); echo ${#x[@]}", "5000\n", 25],
  ["pathname globstar", "shopt -s globstar; x=(/tree/**/*.txt); echo ${#x[@]}", "500\n", 40, { files }],
  ["command substitution", 'for ((i=0;i<200;i++)); do x=$(echo "$i"); done; echo $x', "199\n", 50],
];

for (const [name, script, expect, ceiling, options] of BENCH) {
  test(`l4 perf: ${name} median <= ${ceiling} ms`, async () => {
    const bash = new Bash(options);
    const out = expect ?? (await bash.exec(script)).stdout;
    const ms = await median(bash, script, out);
    console.log(`# l4-perf ${name}: ${ms.toFixed(2)} ms (ceiling ${ceiling})`);
    assert.ok(ms <= ceiling, `${name}: ${ms.toFixed(2)} ms > ${ceiling} ms`);
  });
}

test("l4 perf: pattern strip/replace is linear (50 KiB < 8x 10 KiB)", async () => {
  const small = await median(new Bash(big(5120)), strip, "0 1 10240\n");
  const large = await median(new Bash(big(25600)), strip, "0 1 51200\n");
  assert.ok(large < 8 * Math.max(small, 1), `${large.toFixed(2)} ms vs ${small.toFixed(2)} ms`);
});
