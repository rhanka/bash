// L14a S4 fix round parity replay: the oracle cases of test/cases/l14a-s4-fix.
// The two typed-limit rows halt the shell instead of just failing `awk` (S-L14a-1), which only
// shows up in the post-step `?` env slot, so their oracle stdout/stderr/exit are asserted below.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l14a-s4-fix");
const reportPath = path("../../tmp/parity-report-l14a-s4-fix.json");
const EXCLUSIONS = {
  divergences: {
    "S-L14a-1": "typed AWK runtime limit stops execution with exit 126 and preserves prior stdout; the halted shell leaves no `?` env slot, so these rows assert stdout/stderr/exit directly",
  },
  cases: {
    "l14a-s4-fix/04b-concat-limit-diagnostic": "S-L14a-1: maxStringLength concatenation halt",
    "l14a-s4-fix/05b-float-precision-limit-diagnostic": "S-L14a-1: printf float precision halt",
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("typed limit rows keep the oracle diagnostics", async () => {
    for (const id of Object.keys(EXCLUSIONS.cases)) {
      const entry = cases.find((c) => c.id === id);
      const snap = JSON.parse(readFileSync(join(casesDir, `${entry.name}.snap.json`), "utf8"));
      const r = await runCase(sentropic, entry.obj);
      assert.equal(r.outcome, "ok", `${id}: ${r.defect?.message ?? r.message}`);
      for (const [i, step] of r.result.steps.entries()) {
        for (const k of ["stdout", "stderr", "exitCode"]) assert.equal(step[k], snap.steps[i][k], `${id} steps[${i}].${k}`);
      }
    }
  });
  test("10,000 records through the three pin sites keep the string pool bounded", async () => {
    // Each record runs one field store, one print argument and one NF store, each on a
    // fresh 4,000-byte concatenation. Retaining those caller-owned strings (the r1 pin
    // shape) leaked one pooled slot per operation and died on the live-byte limit
    // within a few thousand records; pinning record spans only reuses the slots.
    const concat20 = Array(20).fill("$2").join(" ");
    const session = await sentropic.create({ engine: { executionLimits: { maxLiveBytes: 80 * 1024 * 1024 } } });
    try {
      const r = await session.exec({
        script: `awk '{ ($1 = ${concat20}); print ${concat20}; (NF = ${concat20}) }' | wc -c`,
        stdin: `${"h " + "a".repeat(200)}\n`.repeat(10_000),
      });
      assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "40010000\n", ""]);
    } finally {
      await session.dispose();
    }
  });
  test("l14a-s4-fix parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
    assert.equal(report.cases, cases.length);
  });
}
