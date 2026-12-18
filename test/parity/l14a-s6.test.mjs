import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (r) => fileURLToPath(new URL(r, import.meta.url));
const casesDir = path("../cases/l14a-s6");
const DEPTH = "l14a-s6/47d-raised-depth";
const EXCLUSIONS = {
  divergences: { "S-L14a-5": "empty and directory redirect targets are rejected, preserving VFS topology" },
  cases: {
    [DEPTH]: "V107: typed recursion limit halts before publishing the shell status",
    "l14a-s6/54-parents-and-ignored": "S-L14a-5: empty path and directory target replacement stays inside the VFS path rules",
  },
};
if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir); const outcomes = [];
  for (const entry of cases) test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o); if (o.status === "failed") throw new Error(o.message); if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
  test("47d matches the oracle except for the halted shell's status entry", async () => {
    const entry = cases.find(c => c.id === DEPTH);
    const snap = JSON.parse(readFileSync(`${casesDir}/${entry.snapRel}.snap.json`, "utf8"));
    assert.equal(snap.caseHash, entry.hash);
    const actual = await runCase(sentropic, entry.obj);
    assert.equal(actual.outcome, "ok");
    for (const step of snap.steps) {
      if (step.exitCode !== 126) continue;
      assert.equal(step.env["?"], "126");
      delete step.env["?"];
    }
    assert.deepEqual(actual.result, { steps: snap.steps, fs: snap.fs });
  });
  test("l14a-s6 parity report", () => {
    const r = buildReport(outcomes, invalid); writeReport(r, path("../../tmp/parity-report-l14a-s6.json"));
    assert.deepEqual([r.failed, r.notCovered, r.cases], [0, 0, cases.length]);
  });
}
