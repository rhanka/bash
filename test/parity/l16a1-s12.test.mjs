import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s12");

test("31-bzip-write pins both tar member sets and the extracted file", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s12/31-bzip-write"]);
  const [entry] = cases;
  const file = path("../cases/l16a1-s12/31-bzip-write.snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(entry.obj.steps.map(({ script }) => script), [
    "tar -cjvf t d; tar -xOjf t d/b.txt",
    "tar --bzip2 -cf t d/a; tar -tf t",
  ]);
  const ok = { env: { "?": "0" }, exitCode: 0 };
  assert.deepEqual(snap.steps, [
    { ...ok, stdout: entry.obj.files["/d/b.txt"], stderr: "d/\nd/a\nd/b.txt\nd/n/\nd/n/i\n" },
    { ...ok, stdout: "d/a\n", stderr: "" },
  ]);
});

// A13 owns tar registration. Replay strictly as soon as the command exists.
if (existsSync(path("../../kernel/src/cmd/tar.rs"))) {
  defineParityTests({
    adapter: path("../../harness/parity/sentropic-adapter.mjs"),
    casesDir, snapshotsDir: casesDir, exclusions: {},
    reportPath: path("../../tmp/parity-report-l16a1-s12.json"),
  });
}
