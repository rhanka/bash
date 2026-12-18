import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { scanCommandFiles } from "../../tools/build.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s9/");
const registered = scanCommandFiles(path("../../kernel/src/cmd")).includes("tar");
const missing = "tar: new: Cannot open: No such file or directory\n";
const dir = "d/\nd/a\nd/b.txt\nd/n/\nd/n/i\n";
const expected = {
  "27-append": [["x\nd/a\n"], ["d/a\nx\n"], ["XX"], ["", missing.repeat(2), 2]],
  "28-gzip": [[dir, dir], ["X"], ["x\n"],
    [dir, "tar: Cannot append/update compressed archives - decompress first\n"]],
};

test("A9 pins append order, duplicates and readback after compressed refusal", (t) => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name }) => name), Object.keys(expected));
  for (const entry of cases) {
    const file = casesDir + entry.snapRel + ".snap.json";
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(entry.obj.steps.length, snap.steps.length);
    assert.deepEqual(snap.steps, expected[entry.name].map(([stdout, stderr = "", exitCode = 0]) => ({
      env: { "?": String(exitCode) }, exitCode, stdout, stderr,
    })));
  }
  if (!registered) t.diagnostic("A9 tests the transformations natively. A13 registers tar for shell replay.");
});

if (registered) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s9.json"),
  });
}
