import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

// S17 checks the destination transformation natively in case_36_parents.
// A13 replays the composite script once tar is registered.
test("36-parents pins the member, extraction root and complete output tree", () => {
  const dir = fileURLToPath(new URL("../cases/l16a1-s17/", import.meta.url));
  const { cases, invalid } = loadCases(dir);
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 1);
  const [fixture] = cases;
  assert.equal(fixture.id, "l16a1-s17/36-parents");
  const file = dir + fixture.snapRel + ".snap.json";
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, fixture.id);
  assert.equal(snap.caseHash, fixture.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(fixture.obj.files, { "/d/f": "safe" });
  assert.deepEqual(fixture.obj.steps, [{
    replaceEnv: true, script: "tar -cf t d; mkdir o; tar -xf t -C o; cat o/d/f; rm t",
  }]);
  const contents = fixture.obj.files["/d/f"];
  assert.deepEqual(snap.steps, [{ env: { "?": "0" }, exitCode: 0, stderr: "", stdout: contents }]);
  const directory = { kind: "directory", mode: 0o755 };
  assert.deepEqual(snap.fs, {
    "/o": directory,
    "/o/d": directory,
    "/o/d/f": { kind: "file", mode: 0o644, content: { base64: Buffer.from(contents).toString("base64") } },
  });
});
