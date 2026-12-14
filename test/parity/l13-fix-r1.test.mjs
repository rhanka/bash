// L13 fix lane 162-r1 parity replay (strict cases), with the divergence rows the fix lane records
// excluded by name: their snapshots keep the reference and `test/l13-fix-r1.test.mjs` asserts our
// behaviour directly.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l13-fix-r1");
const reportPath = path("../../tmp/parity-report-l13-fix-r1.json");
const base = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const EXCLUSIONS = {
  divergences: {
    "P-L13-14": "w targets: no create/truncate, ignored failures, mention order and normalized errors",
    "P-L13-15": "w /dev/stdout writes an ordinary file and nothing to the stream",
    "P-L13-16": "r of an empty file adds an empty line, and an r source is a stream path",
    "S-L13-4": "file-name table lookups are unmetered, so a 32-name script returns 0",
    ...base.divergences,
  },
  cases: { ...base.cases },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases.filter((c) => c.id.startsWith("l13-fix-r1/"))) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l13-fix-r1 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}
