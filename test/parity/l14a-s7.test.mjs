import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (r) => fileURLToPath(new URL(r, import.meta.url));
const casesDir = path("../cases/l14a-s7");
const EXCLUSIONS = {
  divergences: {
    "S-L14a-1": "typed AWK runtime exhaustion stops the enclosing execution with exit 126",
    "S-L14a-3": "the shared descriptor ceiling bounds retained file cursors",
    "S-L14a-4": "explicit file reads charge the same maxInputBytes account as main input",
  },
  cases: Object.fromEntries([
    ["63-input-budget-getline", "shared input budget stops file getline with the typed limit"],
    ["63b-descriptor-cap", "descriptor ceiling bounds retained file cursors"],
  ].map(([k, w]) => [`l14a-s7/${k}`, `S-L14a-1/S-L14a-3/S-L14a-4: ${w}`])),
};
if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir); const outcomes = [];
  for (const entry of cases) test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o); if (o.status === "failed") throw new Error(o.message); if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
  test("l14a-s7 parity report", () => {
    const r = buildReport(outcomes, invalid); writeReport(r, path("../../tmp/parity-report-l14a-s7.json"));
    assert.deepEqual([r.failed, r.notCovered, r.cases], [0, 0, cases.length]);
  });
}
