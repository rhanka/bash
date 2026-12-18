import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const snapshotsDir = fileURLToPath(new URL("../cases/l15b1-s5/", import.meta.url));
const { cases, invalid } = loadCases(snapshotsDir);
const linked = existsSync(new URL("../../kernel/src/cmd/yq.rs", import.meta.url));

test("Y5 pins all query and file steps", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name, obj }) => [name, obj.steps.length]),
    [["09-query", 9], ["10-files", 6]]);
});

for (const entry of cases) {
  test(entry.id, async (t) => {
    const path = join(snapshotsDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(path, "utf8")), path);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    for (const step of snap.steps) assert.equal(step.env["?"], String(step.exitCode));
    if (!linked) return t.diagnostic("Native y_run tests cover these steps until Y7 registers yq.");
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
