import assert from "node:assert/strict";
import { test } from "node:test";
import { runParity } from "../../harness/parity/replay.mjs";

test("all LA1 oracle cases pass", async () => {
  const { report, outcomes } = await runParity({
    adapter: "harness/parity/la1-adapter.mjs", casesDir: "test/cases/la1",
    snapshotsDir: "test/snapshots/la1", exclusions: "test/parity/exclusions.json",
  });
  assert.deepEqual([report.cases, report.passed, report.failed, report.notCovered, report.excluded],
    [15, 15, 0, 0, {}], JSON.stringify(outcomes.filter((outcome) => outcome.status !== "passed")));
});
