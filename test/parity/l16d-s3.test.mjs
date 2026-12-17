import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s3");

test("L16d S3 pins all 16 native walk probes and their file changes", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16d-s3/05-files", "l16d-s3/06-ignore"]);
  for (const entry of cases) {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    const files = entry.name === "05-files";
    assert.equal(snap.steps.length, files ? 10 : 6);
    assert.equal(snap.steps.length, entry.obj.steps.length);
    assert.deepEqual(snap.fs, files ? {} : { "/src/link": { kind: "symlink", target: "sub" } });
    for (const { stdout, ...step } of snap.steps) {
      const exitCode = stdout.length ? 0 : 1;
      assert.deepEqual(step, { exitCode, stderr: "", env: { "?": String(exitCode) } });
    }
  }
});

// R5 introduces the command. A missing registry entry must then fail replay.
if (existsSync(path("../../kernel/src/cmd/rg.rs"))) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16d-s3.json"),
  });
}
