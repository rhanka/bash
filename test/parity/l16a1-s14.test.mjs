import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

test("33-lazy pins the three oracle gzip observations used by the native matcher test", () => {
  const dir = path("../cases/l16a1-s14");
  const { cases, invalid } = loadCases(dir);
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 1);
  const [fixture] = cases;
  const file = path(`../cases/l16a1-s14/${fixture.snapRel}.snap.json`);
  const snapshot = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);

  assert.equal(snapshot.case, fixture.id);
  assert.equal(snapshot.caseHash, fixture.hash);
  assert.equal(snapshot.status, "recorded");
  assert.deepEqual(snapshot.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(snapshot.fs, {});
  assert.deepEqual(fixture.obj.steps.map(({ script }) => script),
    [1, 6, 9].map((level) => `gzip -${level}c in | base64`));
  assert.equal(snapshot.steps.length, 3);
  for (const step of snapshot.steps) {
    const { stdout, ...observation } = step;
    assert.deepEqual(observation, { env: { "?": "0" }, exitCode: 0, stderr: "" });
    assert.match(stdout, /^[A-Za-z0-9+/]+={0,2}\n$/);
  }
});
