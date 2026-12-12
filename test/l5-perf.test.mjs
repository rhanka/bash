// L5 gate 7, slice L5-1 construct: 1 000 function calls with two arguments and one `local`.
// The ceilings are ratios against the calibration workload of `perf-relative.mjs`, not milliseconds: a
// loaded runner slows both sides, so it no longer fails the gate without a code regression (owner
// decision 12/12). Derived on main with this very protocol (13 interleaved samples after 3 warm-ups,
// ratio of the least disturbed samples of each side) over 16 runs at load 33-40. A frame and a `local`
// per call make these two subjects the most contention-sensitive ones, so their margin is 1.65 x the
// median ratio measured instead of the 1.5 x the L4 gates use, rounded up to the next 0.1: function
// calls 4.46 -> 7.4 (25 ms absolute), eval 5.61 -> 9.3 (40 ms absolute). The ratio stayed within 20 %
// of its median in those runs, and 20 further runs at load up to 52 kept it at most 0.83 of the
// ceiling, while a 2x regression lifts it to 2x the median, 21 % over the ceiling.
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { assertWithinRatio } from "./perf-relative.mjs";

test("l5 perf: 1 000 function calls with 2 arguments and one local, within 7.4x the calibration workload (25 ms on a quiet machine)", async () => {
  const script = 'f() { local x=$1; s=$x$2; }; for ((i=0;i<1000;i++)); do f a b; done; echo $s';
  await assertWithinRatio(new Bash(), { name: "l5 function calls", script, expect: "ab\n", ceiling: 7.4, absolute: 25 });
});

test("l5 perf (L5-6): 1 000 eval 'x=$((x+1))', within 9.3x the calibration workload (40 ms on a quiet machine)", async () => {
  const script = "x=0; for ((i=0;i<1000;i++)); do eval 'x=$((x+1))'; done; echo $x";
  await assertWithinRatio(new Bash(), { name: "l5 eval", script, expect: "1000\n", ceiling: 9.3, absolute: 40 });
});
