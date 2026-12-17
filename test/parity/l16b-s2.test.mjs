import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { resolveTarget } from "../../host/node/net-address.js";

const casesDir = fileURLToPath(new URL("../cases/l16b-s2", import.meta.url));

// N9 replays the shell. At N2 exercise the resolution decision behind both
// invocations directly, including the exact denial shown by curl.
test("l16b-s2/03-resolution rejects the fixture address before transport", async () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l16b-s2/03-resolution"]);
  const [entry] = cases;
  const file = join(casesDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(snap.fs, {});
  assert.equal(snap.steps.length, 2);
  assert.equal(entry.obj.steps.length, 2);

  const { denyPrivateRanges, allowedUrlPrefixes } = entry.obj.engine.network;
  let lookups = 0;
  const lookup = () => { lookups++; return []; };
  for (const [i, { script }] of entry.obj.steps.entries()) {
    const url = script.split(" ").at(-1);
    assert.equal(url, allowedUrlPrefixes[0] + "/ok");
    const expected = snap.steps[i];
    assert.equal(expected.exitCode, 7);
    assert.deepEqual(expected.env, { "?": "7" });
    assert.equal(expected.stdout, "");
    await assert.rejects(resolveTarget(url, denyPrivateRanges, lookup), (error) => {
      assert.equal(error.code, "access-denied");
      assert.equal(expected.stderr, "curl: (7) " + error.message + "\n");
      return true;
    });
    assert.deepEqual(await resolveTarget(url, false, lookup), { address: "127.0.0.1", family: 4 });
  }
  assert.equal(lookups, 0);
});
