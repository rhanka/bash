import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (r) => fileURLToPath(new URL(r, import.meta.url));
const casesDir = path("../cases/l14a-s6-fix");
const CASE_ID = "l14a-s6-fix/01-reserved-dispatch";
const EXCLUSIONS = {
  divergences: { "S-awk-str-1": "sprintf fails loudly until feat/awk-builtins-sprintf-math implements it" },
  cases: { [CASE_ID]: "S-awk-str-1: step 1 calls sprintf which now errors instead of returning empty" },
};
if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir); const outcomes = [];
  for (const entry of cases) test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o); if (o.status === "failed") throw new Error(o.message); if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
  test("01-reserved-dispatch matches except sprintf fails loudly", async () => {
    const entry = cases.find((c) => c.id === CASE_ID);
    const snap = JSON.parse(readFileSync(`${casesDir}/${entry.snapRel}.snap.json`, "utf8"));
    assert.equal(snap.caseHash, entry.hash);
    const actual = await runCase(sentropic, entry.obj);
    assert.equal(actual.outcome, "ok");
    assert.deepEqual(actual.result.steps[0], snap.steps[0]);
    assert.deepEqual(actual.result.steps[2], snap.steps[2]);
    assert.deepEqual(actual.result.steps[3], snap.steps[3]);
    assert.equal(actual.result.steps[1].exitCode, 2);
    assert.equal(actual.result.steps[1].stderr, "awk: function 'sprintf()' is not implemented\n");
  });
  test("l14a-s6-fix parity report", () => {
    const r = buildReport(outcomes, invalid); writeReport(r, path("../../tmp/parity-report-l14a-s6-fix.json"));
    assert.deepEqual([r.failed, r.notCovered, r.cases], [0, 0, cases.length]);
  });
}
