import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = relative => fileURLToPath(new URL(relative, import.meta.url));
const outcomes = [];
for (const slice of [1, 2, 3, 4, 5, 14, 15, 19]) {
  const snapshotsDir = path("../cases/l16a1-s" + slice);
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  for (const entry of cases) {
    test(entry.id, async () => {
      const result = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: {} });
      outcomes.push(result);
      assert.equal(result.status, "passed", result.message ?? result.reason);
    });
  }
}

test("all 29 gzip family snapshots pass without exclusions", () => {
  const report = buildReport(outcomes, []);
  writeReport(report, path("../../tmp/parity-report-l16a1-s5.json"));
  assert.equal(report.passed, 29);
});
