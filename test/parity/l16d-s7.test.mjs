import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s7");

test("13-ignore-rules pins all four native selection probes", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16d-s7/13-ignore-rules"]);
  const [entry] = cases;
  const file = path(`../cases/l16d-s7/${entry.snapRel}.snap.json`);
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.fs, {});
  assert.deepEqual(entry.obj.steps.map(({ script }) => script), [
    "rg --files", "rg --files --hidden", "rg --files -uu -g '!cache/*'", "rg --files --no-ignore -t ts",
  ]);
  assert.equal(snap.steps.length, 4);
  for (const { stdout, ...step } of snap.steps) {
    assert.deepEqual(step, { exitCode: 0, stderr: "", env: { "?": "0" } });
  }
});

// S5 owns registration. Once present, even a broken registration must fail replay.
if (existsSync(path("../../kernel/src/cmd/rg.rs"))) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16d-s7.json"),
  });
}
