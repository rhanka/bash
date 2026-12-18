import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s10");

test("29-bwt pins both BZh9 listings used by the native transform tests", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s10/29-bwt"]);
  const [entry] = cases;
  const file = path("../cases/l16a1-s10/29-bwt.snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(entry.obj.files, { "/d/a": "A", "/d/b.txt": "beta", "/d/n/i": "I", "/x": "X" });
  assert.deepEqual(snap.steps, ["BZh9d/\nd/a\nd/b.txt\nd/n/\nd/n/i\n", "BZh9x\n"].map(
    (stdout) => ({ stdout, stderr: "", exitCode: 0, env: { "?": "0" } })));
});

// S13 owns the command. Once present, replay both scripts with no exclusions.
if (existsSync(path("../../kernel/src/cmd/tar.rs"))) {
  defineParityTests({
    adapter: path("../../harness/parity/sentropic-adapter.mjs"),
    casesDir, snapshotsDir: casesDir, exclusions: {},
    reportPath: path("../../tmp/parity-report-l16a1-s10.json"),
  });
}
