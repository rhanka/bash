import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (r) => fileURLToPath(new URL(r, import.meta.url));
const casesDir = path("../cases/l14a-s5");
const EXCLUSIONS = {
  divergences: { "S-L14a-1": "typed AWK runtime limit stops execution with exit 126 and preserves prior stdout" },
  cases: Object.fromEntries([
    ["13-string-concat-limit", "maxStringLength concatenation"], ["41b-loop-iteration-limits", "maxAwkIterations loop cap"],
    ["43a-array-element-limit", "maxArrayElements array limit"], ["73c-array-key-stress", "maxArrayElements stress limit"],
  ].map(([k, w]) => [`l14a-s5/${k}`, `S-L14a-1: ${w} preserves prior stdout, skips END, halts shell`])),
};
if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir); const outcomes = [];
  for (const entry of cases) test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o); if (o.status === "failed") throw new Error(o.message); if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
  test("l14a-s5 parity report", () => {
    const r = buildReport(outcomes, invalid); writeReport(r, path("../../tmp/parity-report-l14a-s5.json"));
    assert.deepEqual([r.failed, r.notCovered, r.cases], [0, 0, cases.length]);
  });
}
