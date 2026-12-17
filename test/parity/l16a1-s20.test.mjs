import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s20/");
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("tar");

test("39-tar-read pins extraction followed by full and selected listings", (t) => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s20/39-tar-read"]);
  const [entry] = cases;
  const file = casesDir + entry.snapRel + ".snap.json";
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(entry.obj.files, { "/d/f": "read" });
  assert.equal(entry.obj.steps.length, 2);
  assert.deepEqual(snap.steps, ["readd/\nd/f\n", "d/f\n"].map((stdout) => ({
    env: { "?": "0" }, exitCode: 0, stderr: "", stdout,
  })));
  if (!registered) t.diagnostic("A20 compares both outputs in oracle_39_tar_read. A13 registers tar for replay.");
});

if (registered) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s20.json"),
  });
}
