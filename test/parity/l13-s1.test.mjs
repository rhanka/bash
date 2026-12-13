// L13 S1 parity replay (strict cases) with the Group D rows of spec L13 §8.1 excluded by name:
// their snapshots record the reference and `test/l13-s1.test.mjs` asserts our behaviour directly.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l13");
const reportPath = path("../../tmp/parity-report-l13-s1.json");
const base = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const EXCLUSIONS = {
  divergences: {
    "P-L13-1": "address regexes follow the s dialect",
    "P-L13-2": "an invalid regex is a diagnostic, status 1",
    "P-L13-3": "POSIX BRE backreferences work",
    "P-L13-4": "s///Ng replaces from the Nth match on",
    "P-L13-13": "a range end regex is first eligible on the next line",
    "P-L13-17": "#n as the first line of a -f script turns -n on",
    ...base.divergences,
  },
  cases: {
    "l13/s1-08-stdin": "step 5 makes `a.txt` the script, the a command lands in S2",
    ...base.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases.filter((c) => c.id.startsWith("l13/s1-"))) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l13-s1 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}
