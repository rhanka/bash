// L14a S4 parity replay: strict cases with Group D rows (spec L14a §9.1) excluded by ID
// and asserted directly in `test/l14a-s4.test.mjs`.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l14a-s4");
const reportPath = path("../../tmp/parity-report-l14a-s4.json");
const EXCLUSIONS = {
  divergences: {
    "S-L14a-1": "typed AWK runtime limit stops execution with exit 126 and preserves prior stdout (drops stdout on maxOutputSize)",
    "S-L14a-2": "fields and split count enforce maxArrayElements before expansion",
    "S-L14a-3": "regex-program compile cap enforced with exit 126 and typed limit",
  },
  cases: {
    "l14a-s4/19-field-element-limit": "S-L14a-2: field expansion/split enforces maxArrayElements at 3",
    "l14a-s4/32a-input-limit": "S-L14a-1: maxInputBytes preserves prior stdout, skips END, halts shell",
    "l14a-s4/32b-output-limit": "S-L14a-1: maxOutputSize drops stdout, skips END, halts shell",
    "l14a-s4/41a-record-limit": "S-L14a-1: maxAwkIterations preserves prior stdout, skips END, halts shell",
    "l14a-s4/51a-ofmt-width-limit": "S-L14a-1: maxStringLength OFMT width preserves prior stdout, skips END, halts shell",
    "l14a-s4/73b-long-regex": "S-L14a-3: regex-program compile cap at 1000 instructions",
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l14a-s4 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
    assert.equal(report.cases, cases.length);
  });
}
