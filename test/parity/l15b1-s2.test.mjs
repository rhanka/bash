// Before Y7 the native y_flow tests decode these same steps into the jq arena.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b1-s2");
const { cases, invalid } = loadCases(snapshotsDir);
const registered = existsSync(path("../../kernel/src/cmd/yq.rs"));

test("Y2 covers the scalar and flow groups", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name, obj }) => [name, obj.steps.length]),
    [["03-scalars", 6], ["04-flow", 5], ["review-keys", 8], ["review-lines", 12],
      ["review-messages", 19], ["review-pairs", 38]]);
});

for (const entry of cases) {
  test(`${entry.id} recorded evidence`, async (t) => {
    const file = join(snapshotsDir, `${entry.snapRel}.snap.json`);
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    if (!registered) {
      t.diagnostic("Native parser coverage only. Shell replay starts with yq registration in Y7.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
