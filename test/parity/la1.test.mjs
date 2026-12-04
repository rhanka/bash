import assert from "node:assert/strict";
import { test } from "node:test";
import adapter from "../../harness/parity/la1-adapter.mjs";
import { runParity } from "../../harness/parity/replay.mjs";

test("the LA1 adapter fails a declared rejection when exec resolves", async () => {
  const shell = await adapter.create({ files: {}, cwd: "/input", engine: { la1: true, rejectSteps: [2] } });
  const stdout = JSON.stringify({ name: "Error", message: "expected rejection" });
  const step = { script: `printf '%s' '${stdout}'` };
  assert.equal((await shell.exec(step)).stdout, stdout);
  await assert.rejects(shell.exec(step), { name: "AssertionError", message: "step 2 was expected to reject" });
});

test("all LA1 oracle cases pass", async () => {
  const { report, outcomes } = await runParity({
    adapter: "harness/parity/la1-adapter.mjs", casesDir: "test/cases/la1",
    snapshotsDir: "test/snapshots/la1", exclusions: "test/parity/exclusions.json",
  });
  assert.deepEqual([report.cases, report.passed, report.failed, report.notCovered, report.excluded],
    [15, 15, 0, 0, {}], JSON.stringify(outcomes.filter((outcome) => outcome.status !== "passed")));
});
