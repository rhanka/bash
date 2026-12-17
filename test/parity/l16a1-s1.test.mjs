// L16a-1 S1. inflate::tests::recorded_zcat_members exercises the native decoder
// on every case. Once S5 registers zcat, also require strict end-to-end replay.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import { getCommandNames } from "../../host/index.js";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const dir = fileURLToPath(new URL("../cases/l16a1-s1/", import.meta.url));
const { cases, invalid } = loadCases(dir);
const registered = getCommandNames().includes("zcat");

test("gzip corpus covers all block encodings", () => {
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 10);
  const kinds = cases.slice(0, 3).map(({ obj }) => (Buffer.from(obj.files["/f.gz"].base64, "base64")[10] >> 1) & 3);
  assert.deepEqual(kinds, [0, 1, 2]);
});

for (const entry of cases) {
  test(entry.id + " fixture integrity", () => {
    const path = join(dir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(path, "utf8")), path);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.deepEqual(snap.fs, {});
    assert.deepEqual(entry.obj.steps, [{ replaceEnv: true, script: "zcat f.gz" }]);
    assert.equal(snap.steps.length, 1);
    const step = snap.steps[0];
    assert.deepEqual(step.env, { "?": String(step.exitCode) });
    const compressed = Buffer.from(entry.obj.files["/f.gz"].base64, "base64");
    if (step.exitCode === 0) {
      assert.equal(step.stderr, "");
      assert.deepEqual(gunzipSync(compressed), Buffer.from(step.stdout));
    } else {
      assert.equal(step.exitCode, 1);
      assert.equal(step.stdout, "");
      assert.match(step.stderr, /^zcat: f\.gz: .+\n$/);
      assert.throws(() => gunzipSync(compressed));
    }
  });

  if (registered) test(entry.id + " shell", async () => {
    const result = await evaluateCase({ adapter, entry, snapshotsDir: dir, exclusions: {} });
    assert.equal(result.status, "passed", result.message);
  });
}
