import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s11");

test("S11 native inputs match both recorded bzip2 snapshots", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16a1-s11/30-bzip-read", "l16a1-s11/40-bzip-vector"]);
  const [read, vector] = cases.map((entry) => {
    const file = path(`../cases/l16a1-s11/${entry.snapRel}.snap.json`);
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.steps.length, entry.obj.steps.length);
    return snap;
  });
  const files = cases[0].obj.files;
  assert.deepEqual(read.steps, [
    ...[files["/d/a"], files["/x"]].map((stdout) => ({ stdout, stderr: "", exitCode: 0, env: { "?": "0" } })),
    { stdout: "", stderr: "tar: Invalid tar archive format\n", exitCode: 2, env: { "?": "2" } },
  ]);
  assert.deepEqual(cases[1].obj.files, { "/f": "fixture\n" });
  assert.equal(Buffer.from(vector.steps[0].stdout, "base64").toString("ascii", 0, 4), "BZh9");
  assert.equal(vector.steps[0].exitCode, 0);
  assert.deepEqual(vector.fs, {});
});

// V106 covers only the encoder byte comparison. S13 checks both streams.
if (existsSync(path("../../kernel/src/cmd/tar.rs"))) {
  defineParityTests({
    adapter: path("../../harness/parity/sentropic-adapter.mjs"),
    casesDir, snapshotsDir: casesDir, exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16a1-s11.json"),
  });
}
