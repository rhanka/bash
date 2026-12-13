// L5 gate 7 per-construct workloads (spec/lots/L5.md: 1 000 function calls with two arguments and
// one `local`, and 1 000 eval 'x=$((x+1))'). The timing judgment moved to the bench job (owner
// decision 12/12: the CI gate compares @sentropic/bash with just-bash 3.6.0 on the same runner,
// per workload, never with an absolute latency or a JavaScript calibration). What stays here is
// the workload list as functional cases: each script still runs and must reproduce its oracle,
// and the bench re-uses the same table, so the two sides cannot drift apart.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { PERF_WORKLOADS } from "../bench/workloads.mjs";

for (const { id, lot, title, script, expect, options } of PERF_WORKLOADS.filter((w) => w.lot === "l5")) {
  test(`l5 perf workload: ${title}`, async () => {
    const r = await new Bash(options).exec(script);
    assert.deepEqual({ stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode },
      { stdout: expect, stderr: "", exitCode: 0 }, id);
  });
}
