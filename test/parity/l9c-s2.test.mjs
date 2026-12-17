import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l9c-s2");
const { cases, invalid } = loadCases(snapshotsDir);
const outcomes = [];
for (const entry of cases) {
  test(entry.id, async () => {
    const result = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: path("./exclusions.json") });
    outcomes.push(result);
    assert.equal(result.status, "passed", result.message ?? result.reason);
  });
}

test("strings replays all five oracle groups", () => {
  writeReport(buildReport(outcomes, invalid), path("../../tmp/parity-report-l9c-s2.json"));
  assert.deepEqual(invalid, []);
  assert.equal(outcomes.length, 5);
});
