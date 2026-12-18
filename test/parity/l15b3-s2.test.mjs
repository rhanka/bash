// cmd::parts::y_csv::tests exercises the recorded steps natively before I4.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b3-s2");
const { cases, invalid } = loadCases(snapshotsDir);
const active = existsSync(path("../../kernel/src/cmd/yq.rs")) &&
  existsSync(path("../../kernel/src/cmd/parts/y_ic.rs"));

test("I2 covers all CSV input and option probes", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name, obj }) => [name, obj.steps.length]), [
    ["03-csv", 8], ["04-options", 3],
  ]);
});

for (const entry of cases) {
  test(entry.id, async (t) => {
    const file = join(snapshotsDir, `${entry.snapRel}.snap.json`);
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    assert.deepEqual(snap.fs, {});
    for (const step of snap.steps) assert.deepEqual(step.env, { "?": String(step.exitCode) });
    if (!active) {
      t.diagnostic("Native CSV reader coverage. Full shell replay starts with yq and y_ic.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
