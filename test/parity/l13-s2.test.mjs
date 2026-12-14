// L13 S2 parity replay (strict cases) with the Group D rows of spec L13 §8.1 excluded by name:
// their snapshots record the reference and `test/l13-s2.test.mjs` asserts our behaviour directly.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l13");
const reportPath = path("../../tmp/parity-report-l13-s2.json");
const base = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const EXCLUSIONS = {
  divergences: {
    "P-L13-5": "t is taken only after a replacement",
    "P-L13-6": "c on a range writes its text once, at the range end",
    "P-L13-7": "n and N flush queued text before the read",
    "P-L13-8": "a doubled backslash in a i c text is one backslash",
    "P-L13-18": "l writes \\n, octal bytes and folds its lines",
    ...base.divergences,
  },
  cases: {
    "l13/s2-11-append-order": "step 4 covers the §5.4 insert order, asserted in test/l13-s2.test.mjs",
    "l13/s2-16-coverage-s2": "step 5 covers P-L13-18 on a multiline pattern, asserted in test/l13-s2.test.mjs",
    "l13/s2-17-d-restart-limit": "step 2 covers S-L13-3, asserted in test/l13-s2.test.mjs",
    ...base.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases.filter((c) => c.id.startsWith("l13/s2-"))) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l13-s2 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}
