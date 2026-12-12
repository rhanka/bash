// L5 gate 7, slice L5-1 construct: 1 000 function calls with two arguments and one `local`.
// The ceilings are ratios against the calibration workload of `perf-relative.mjs`, not milliseconds: a
// loaded runner slows both sides, so it no longer fails the gate without a code regression (owner
// decision 12/12). Derived on this branch with this very protocol (3 warm-ups, then 13 clean pairs of
// eight blocks, gate on the median pair ratio) over 18 runs at OS load 33-60 on 32 cores: 6 while the
// machine was busy, 6 with 16 extra CPU hogs, 6 with 8 bursty hogs (102 ms busy / 41 ms idle).
// Median ratio measured, then ceiling = 1.35 x median rounded up to the next 0.01, and the absolute
// ceiling it replaces: function calls 1.50 -> 2.02 (25 ms), eval 1.82 -> 2.47 (40 ms).
// The ratio stayed within 1.13x of its median over those runs (worst deflation 7 %, worst inflation
// 5 %), so both ceilings keep 28-29 % headroom over the worst ratio measured, while doubling the
// iteration count raised the ratio 1.96-2.01x and failed the gate in all 8 runs (45-49 % over).
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { assertWithinRatio } from "./perf-relative.mjs";

test("l5 perf: 1 000 function calls with 2 arguments and one local, within 2.02x the calibration workload (25 ms on a quiet machine)", async () => {
  const script = 'f() { local x=$1; s=$x$2; }; for ((i=0;i<1000;i++)); do f a b; done; echo $s';
  await assertWithinRatio(new Bash(), { name: "l5 function calls", script, expect: "ab\n", ceiling: 2.02, absolute: 25 });
});

test("l5 perf (L5-6): 1 000 eval 'x=$((x+1))', within 2.47x the calibration workload (40 ms on a quiet machine)", async () => {
  const script = "x=0; for ((i=0;i<1000;i++)); do eval 'x=$((x+1))'; done; echo $x";
  await assertWithinRatio(new Bash(), { name: "l5 eval", script, expect: "1000\n", ceiling: 2.47, absolute: 40 });
});
