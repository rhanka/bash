import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/fix-297b");

test("yq absent results and raised diagnostics match the recorded case", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 1);
  const [entry] = cases;
  const file = join(casesDir, `${entry.snapRel}.snap.json`);
  const snapshot = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snapshot.case, entry.id);
  assert.equal(snapshot.caseHash, entry.hash);
  assert.equal(snapshot.status, "recorded");
  assert.deepEqual(snapshot.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snapshot.steps.length, entry.obj.steps.length);
});

// y_io replays every step natively until yq is registered in Y7.
if (existsSync(path("../../kernel/src/cmd/yq.rs"))) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-fix-297b.json"),
  });
}
