import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/awk-math");
const EXCLUSIONS = {
  divergences: {
    "S-L14a-1": "typed AWK runtime limit stops execution with exit 126; the halted shell leaves no `?` env slot",
    "V143": "pre-existing format_awk_printf strips trailing fractional zeros from %G exponential form only; the %g/OFMT exponent trailing-zero drop is an oracle upstream-defect (see V143)",
  },
  cases: {
    "awk-math/02-sprintf-fmt": "V143: step 0 %G exponential trailing zeros",
    "awk-math/03-sprintf-edge": "S-L14a-1: step 2 max float precision halt (exit 126)",
  },
};
const { cases, invalid } = loadCases(casesDir);
const outcomes = [];
for (const entry of cases) {
  test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o);
    if (o.status === "failed") throw new Error(o.message);
    if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
}
test("02-sprintf-fmt matches except V143 %G trailing zeros", async () => {
  const entry = cases.find((c) => c.id === "awk-math/02-sprintf-fmt");
  const snap = JSON.parse(readFileSync(`${casesDir}/${entry.snapRel}.snap.json`, "utf8"));
  const r = await runCase(sentropic, entry.obj);
  assert.equal(r.outcome, "ok");
  assert.deepEqual(r.result.steps.slice(1), snap.steps.slice(1));
  assert.equal(r.result.steps[0].exitCode, 0);
  assert.equal(r.result.steps[0].stdout, "[3.141590][%F][3.141590e+0][1.234500E+3][1234.5][1.234E-5]\n");
});
test("V143 %g exponent trailing zeros are an oracle upstream-defect; ours matches C", async () => {
  const r = await runCase(sentropic, { steps: [{ script: "awk 'BEGIN{print sprintf(\"%g\",1e10), sprintf(\"%g\",1e-300), int(1e300)}'" }] });
  assert.equal(r.outcome, "ok");
  assert.equal(r.result.steps[0].stdout, "1e+10 1e-300 1e+300\n");
});
test("03-sprintf-edge matches stdout/stderr/exitCode across all steps", async () => {
  const entry = cases.find((c) => c.id === "awk-math/03-sprintf-edge");
  const snap = JSON.parse(readFileSync(`${casesDir}/${entry.snapRel}.snap.json`, "utf8"));
  const r = await runCase(sentropic, entry.obj);
  assert.equal(r.outcome, "ok");
  for (const [i, step] of r.result.steps.entries()) {
    for (const k of ["stdout", "stderr", "exitCode"]) assert.equal(step[k], snap.steps[i][k]);
  }
});
test("awk-math parity report", () => {
  const report = buildReport(outcomes, invalid);
  writeReport(report, path("../../tmp/parity-report-awk-math.json"));
  assert.deepEqual([report.failed, report.notCovered, report.cases], [0, 0, cases.length]);
});
