import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (r) => fileURLToPath(new URL(r, import.meta.url));
const casesDir = path("../cases/l14a-s7");
const PERSISTENT = "l14a-s7/95-persistent-input";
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
EXCLUSIONS.cases[PERSISTENT] = "V108: persistent and competing descriptor inputs checked separately";
if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir); const outcomes = [];
  for (const entry of cases) test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
    outcomes.push(o); if (o.status === "failed") throw new Error(o.message); if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
  });
  test("V108 confines competing input differences to the recorded outputs and read targets", async () => {
    const entry = cases.find(c => c.id === PERSISTENT);
    const snap = JSON.parse(readFileSync(casesDir + "/" + entry.snapRel + ".snap.json", "utf8"));
    assert.equal(snap.caseHash, entry.hash);
    const actual = await runCase(sentropic, entry.obj);
    assert.equal(actual.outcome, "ok");
    const all = "a1\na2\na3\n";
    const expected = [
      ...Array(5).fill(["b=a1\n", "b=\n"]),
      ...Array(5).fill(["a1\n--\n" + all, "a1\n--\n"]),
      [all, "hi\n"],
      ["x:a1\nf1\nf2\n==\n", "x:f1\nf1\nf2\n==\n" + all],
      [all + "a2\na3\na3\n", all + "a2\na3\n"],
      ...Array(2).fill(["a1\n" + all, "a1\n"]),
      ...Array(2).fill(["", "a1\n"]),
    ];
    assert.equal(snap.steps.length, expected.length);
    for (const [i, [oracle, kernel]] of expected.entries()) {
      const step = snap.steps[i];
      assert.equal(step.stdout, oracle);
      step.stdout = kernel;
      if (i < 5 && i !== 2) { // A subshell discards its local read target.
        assert.equal(step.env.b, "a1");
        step.env.b = "";
      }
    }
    assert.deepEqual(actual.result, { steps: snap.steps, fs: snap.fs });
  });
  test("l14a-s7 parity report", () => {
    const r = buildReport(outcomes, invalid); writeReport(r, path("../../tmp/parity-report-l14a-s7.json"));
    assert.deepEqual([r.failed, r.notCovered, r.cases], [0, 0, cases.length]);
  });
}
