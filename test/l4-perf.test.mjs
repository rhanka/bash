// L4 per-expansion performance workloads (spec/lots/L4.md §5). The timing judgment moved to the
// bench job (owner decision 12/12: the CI gate compares @sentropic/bash with just-bash 3.6.0 on
// the same runner, per workload, never with an absolute latency or a JavaScript calibration).
// What stays here is the spec's workload list as functional cases: every script still runs on the
// shipped kernel and must reproduce its oracle, and the bench re-uses the same table, so the two
// sides cannot drift apart.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { PERF_WORKLOADS } from "../bench/workloads.mjs";

for (const { id, lot, title, script, expect, options } of PERF_WORKLOADS.filter((w) => w.lot === "l4")) {
  test(`l4 perf workload: ${title}`, async () => {
    const r = await new Bash(options).exec(script);
    assert.deepEqual({ stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode },
      { stdout: expect, stderr: "", exitCode: 0 }, id);
  });
}
