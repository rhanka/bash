import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s3");
const { cases, invalid } = loadCases(casesDir);

test("S3 binds the native encoder inputs and level order to both recorded snapshots", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(c => c.id), ["l16a1-s3/13-dynamic", "l16a1-s3/14-levels"]);
  for (const [i, entry] of cases.entries()) {
    const file = path("../cases/l16a1-s3/" + entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.deepEqual(snap.fs, {});
    const flags = i === 0 ? ["-c", "-1c", "-9c"] : ["--fast -c", "--best -c", "-6c"];
    const scripts = flags.map(flag => "gzip " + flag + " f | base64");
    if (i === 0) scripts.push("gzip -c f | gunzip | wc -c");
    assert.deepEqual(entry.obj.steps.map(s => s.script), scripts);
    assert.equal(snap.steps.length, scripts.length);
    const size = Buffer.byteLength(entry.obj.files["/f"]);
    for (const [j, { stdout, ...rest }] of snap.steps.entries()) {
      assert.deepEqual(rest, { env: { "?": "0" }, exitCode: 0, stderr: "" });
      if (j === 3) assert.equal(stdout, size + "\n");
      else {
        const member = Buffer.from(stdout, "base64");
        assert.equal(member[10] & 7, 5);
        assert.equal(member.readUInt32LE(member.length - 4), size);
      }
    }
  }
});

test("S3 fixtures contain complete Node zlib members at the recorded levels", () => {
  for (const [name, size, levels] of [
    ["repeat", 65537, [1, 2, 3, 4, 5, 6, 7, 8, 9]],
    ["random", 65537, [1, 6]],
    ["literal", 16383, [1, 6]],
    ["match", 4226300, [1, 6]],
    ["lazy", 16409, [6]],
    ["tail", 16411, [6]],
  ]) {
    const bytes = readFileSync(path(`../cases/l16a1-s3/zlib-${name}.gz`));
    const plain = gunzipSync(bytes);
    assert.equal(plain.length, size * levels.length);
    // Node bundles a zlib whose output depends on its version and CPU features,
    // so the members were recorded once; here they only need to stay complete.
    for (let k = 1; k < levels.length; k++)
      assert.ok(plain.subarray(k * size, (k + 1) * size).equals(plain.subarray(0, size)), name);
  }
});

// S3 verifies every member natively. S5 adds command dispatch and shell replay.
if (scanCommandFiles(path("../../kernel/src/cmd")).includes("gzip")) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16a1-s3.json"),
  });
}
