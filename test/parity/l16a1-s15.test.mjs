import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s15");

test("34-codes pins two final dynamic DEFLATE blocks to the input hash", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.id), ["l16a1-s15/34-codes"]);
  const [entry] = cases;
  const file = path("../cases/l16a1-s15/34-codes.snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.equal(snap.steps.length, 2);
  for (const { stdout, stderr, exitCode } of snap.steps) {
    assert.equal(exitCode, 0);
    assert.equal(stderr, "");
    const gzip = Buffer.from(stdout, "base64");
    assert.equal(gzip[10] & 7, 5);
    assert.equal(gzip.readUInt32LE(gzip.length - 4), Buffer.byteLength(entry.obj.files["/data"]));
  }
});

if (COMMAND_NAMES.includes("gzip")) {
  defineParityTests({
    adapter,
    casesDir,
    snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16a1-s15.json"),
  });
} else {
  test.skip("34-codes shell replay awaits S5 gzip registration. S15 checks both blocks natively");
}
