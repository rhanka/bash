import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s6");
const { cases, invalid } = loadCases(casesDir);
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("tar");

test("A6 native tar fixtures match the pinned oracle hashes", (t) => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.id), ["l16a1-s6/20-header", "l16a1-s6/21-walk"]);
  for (const entry of cases) {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    assert.deepEqual(entry.obj.files, { "/d/a": "A", "/d/b.txt": "beta", "/d/n/i": "I", "/x": "X" });
    const codes = entry.id.endsWith("20-header") ? [0, 0, 2, 2, 0] : [0, 0, 0, 0, 0];
    assert.deepEqual(snap.steps.map((step) => step.exitCode), codes);
  }
  if (!registered) t.diagnostic("A6 covers headers natively. A13 registers tar for command replay.");
});

if (registered) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s6.json"),
  });
}
