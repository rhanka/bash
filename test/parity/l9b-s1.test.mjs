// L9b slice S1 parity replay: strict cases diff empty; Group D cases are
// excluded here and asserted directly in test/l9b-s1-direct.test.mjs.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b-s1");
const reportPath = path("../../tmp/parity-report-l9b-s1.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const S1_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s1/04-dirname-roots": "P-L9b-1",
    "l9b-s1/05-dirname-scan": "P-L9b-1",
    "l9b-s1/20-dirname-zero-five": "P-L9b-1",
    "l9b-s1/23-dirname-dash-word": "P-L9b-1",
    "l9b-s1/24-printenv-list-bare": "P-L9b1-1",
    "l9b-s1/08-printenv-export-set": "P-L9b1-1",
    "l9b-s1/09-printenv-scan": "P-L9b-2",
    "l9b-s1/13-which-slash": "P-L9b-3",
    "l9b-s1/17-cwd-relative": "P-L9b-3",
    "l9b-s1/25-which-unset-path": "unset builtin not implemented on main yet (direct-only case)",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: S1_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9b-s1 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}
