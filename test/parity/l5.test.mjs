import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, summarize, writeReport } from "../../harness/parity/replay.mjs";
import { loadCases, ValidationError } from "../../harness/parity/validate.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l5");
const exclusions = path("./exclusions.json");
const reportPath = path("../../tmp/parity-report-l5-1.json");

if (!existsSync(casesDir)) {
  test("l5-1 parity replay (awaiting test/cases/l5)", (t) => {
    t.skip("test/cases/l5 is not present yet");
  });
} else {
  const { cases, invalid } = loadCases(casesDir);
  const l51Cases = cases.filter((c) => (c.obj.tags ?? []).includes("l5-1"));
  const outcomes = [];

  for (const inv of invalid) {
    test(`invalid case file ${inv.file}`, () => {
      throw new ValidationError(inv.file, inv.message.slice(inv.file.length + 2));
    });
  }
  for (const entry of l51Cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter, entry, snapshotsDir: casesDir, exclusions });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l5-1 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    console.log(summarize(report));
    const written = JSON.parse(readFileSync(reportPath, "utf8"));
    assert.equal(written.cases, l51Cases.length);
    assert.equal(written.failed, 0);
    assert.equal(written.notCovered, 0);
  });
}
