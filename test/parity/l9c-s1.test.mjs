import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9c-s1");
const { cases, invalid } = loadCases(casesDir);
const outcomes = [];

for (const entry of cases) {
  test(entry.id, async () => {
    const result = await evaluateCase({ adapter, entry, snapshotsDir: casesDir, exclusions: {} });
    outcomes.push(result);
    assert.equal(result.status, "passed", result.message ?? result.reason);
  });
}

test("od replays all seven pinned cases", () => {
  const report = buildReport(outcomes, invalid);
  writeReport(report, path("../../tmp/parity-report-l9c-s1.json"));
  assert.deepEqual(invalid, []);
  assert.equal(report.passed, 7);
});
