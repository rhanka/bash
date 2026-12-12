// L5 gate 7, slice L5-1 construct: 1 000 function calls with two arguments and one `local`.
// Each ceiling is 1.7 times the higher median ratio from two local runs, rounded up to 0.01:
// GitHub runners measured 1.37-1.47x the local ratios, and a real 2x regression still exceeds 1.7x.
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { assertWithinRatio } from "./perf-relative.mjs";

test("l5 perf: 1 000 function calls with 2 arguments and one local, within 4.44x the calibration workload (25 ms on a quiet machine)", async () => {
  const script = 'f() { local x=$1; s=$x$2; }; for ((i=0;i<1000;i++)); do f a b; done; echo $s';
  await assertWithinRatio(new Bash(), { name: "l5 function calls", script, expect: "ab\n", ceiling: 4.44, absolute: 25 });
});

test("l5 perf (L5-6): 1 000 eval 'x=$((x+1))', within 5.46x the calibration workload (40 ms on a quiet machine)", async () => {
  const script = "x=0; for ((i=0;i<1000;i++)); do eval 'x=$((x+1))'; done; echo $x";
  await assertWithinRatio(new Bash(), { name: "l5 eval", script, expect: "1000\n", ceiling: 5.46, absolute: 40 });
});
