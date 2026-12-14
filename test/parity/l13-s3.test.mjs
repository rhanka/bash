// L13 S3 parity replay (strict cases) with the Group D rows of spec L13 §8.1 excluded by name:
// their snapshots record the reference and `test/l13-s3.test.mjs` asserts our behaviour directly.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l13");
const reportPath = path("../../tmp/parity-report-l13-s3.json");
const base = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const EXCLUSIONS = {
  divergences: {
    "P-L13-9": "-i with q goes on to the next files",
    "P-L13-11": "-i resets the file mode to 0644",
    "P-L13-12": "-i.bak silently writes no backup",
    "P-L13-14": "w files are not truncated and a write failure is ignored",
    "P-L13-15": "w /dev/stdout and /dev/stderr produce nothing",
    "P-L13-16": "r of an empty file adds an empty line",
    "P-L13-19": "F writes nothing on standard input",
    "P-L13-20": "R emits a trailing empty line for a file ending in a newline",
    "P-L13-21": "s///w writes every executed substitution",
    "P-L13-22": "v validates its version text",
    ...base.divergences,
  },
  cases: {
    "l13/s3-07-r-next": "step 2 covers P-L13-20, asserted in test/l13-s3.test.mjs",
    "l13/s3-08-w": "step 5 covers P-L13-23, steps 1-4 asserted in test/l13-s3.test.mjs",
    "l13/s3-09-s-w": "step 3 covers P-L13-21, asserted in test/l13-s3.test.mjs",
    "l13/s3-11-f-v": "step 4 covers P-L13-19 and P-L13-22, asserted in test/l13-s3.test.mjs",
    "l13/s3-13-coverage-s3": "step 2 covers P-L13-20, coverage ids asserted in test/l13-s3.test.mjs",
    ...base.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases.filter((c) => c.id.startsWith("l13/s3-"))) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l13-s3 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}
