import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s18");
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("tar");

test("A18 pins source order, verbose names and duplicate file data", (t) => {
  const { invalid, cases } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s18/37-tar-source"]);
  const [entry] = cases;
  const file = path("../cases/l16a1-s18/" + entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(entry.obj.files, { "/d/f": "safe" });
  assert.deepEqual(snap.steps.map(s => [s.exitCode, s.env["?"], s.stdout, s.stderr]), [
    [0, "0", "d/\nd/f\n", "d/\nd/f\n"],
    [0, "0", "safesafe", ""],
  ]);
  if (!registered) t.diagnostic("A18 exercises creation natively. A13 adds tar command replay.");
});

if (registered) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16a1-s18.json"),
  });
}
