import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (name) => fileURLToPath(new URL(name, import.meta.url));
const snapshotsDir = path("../cases/l15b3-s1");
const { cases, invalid } = loadCases(snapshotsDir);
const active = existsSync(path("../../kernel/src/cmd/yq.rs")) &&
  existsSync(path("../../kernel/src/cmd/parts/y_ic.rs"));

test("I1 covers both directions and INI review regressions", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name, obj }) => [name, obj.steps.length]), [
    ["01-ini", 4], ["02-ini-out", 4], ["03-reader", 32], ["04-headers", 22],
  ]);
});

for (const entry of cases) {
  test(entry.id, async (t) => {
    const file = path(`../cases/l15b3-s1/${entry.snapRel}.snap.json`);
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.deepEqual(snap.fs, {});
    assert.equal(snap.steps.length, entry.obj.steps.length);
    for (const step of snap.steps) {
      assert.equal(step.exitCode, 0);
      assert.equal(step.stderr, "");
      assert.deepEqual(step.env, { "?": "0" });
    }
    if (!active) {
      t.diagnostic("y_ini native tests replay stdin and stdout until I4 connects yq.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
