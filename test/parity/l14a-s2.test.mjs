// L14a S2 parity replay: recorded oracle cases stay pending until S4 registers
// the `awk` command (spec L14a sections 2 and 7). S2 verifies the same groups
// in-crate through the native test entry; this file activates at S4 by dropping
// the pending map below.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l14a-s2");
const reportPath = path("../../tmp/parity-report-l14a-s2.json");

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const pending = Object.fromEntries(cases.map((c) => [c.id, "pending until S4: awk command registration (L14a S2 is test-only)"]));
  const exclusions = { divergences: {}, cases: pending };
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l14a-s2 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
    assert.equal(report.cases, cases.length);
  });
}
