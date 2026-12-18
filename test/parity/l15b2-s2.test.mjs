import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b2-s2");

const expected = {
  "l15b2-s2/03-xml-out": { success: 5, errors: 0 },
  "l15b2-s2/90-mixed-content": { success: 13, errors: 3 },
};
const { cases, invalid } = loadCases(snapshotsDir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(({ id }) => id), Object.keys(expected));

for (const entry of cases) test(entry.id, async (t) => {
  const file = join(snapshotsDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  const { success, errors } = expected[entry.id];
  assert.equal(entry.obj.steps.length, success + errors);
  assert.equal(snap.steps.length, success + errors);
  assert.deepEqual(snap.fs, {});
  for (const [index, step] of snap.steps.entries()) {
    const code = index < success ? 0 : 5;
    assert.deepEqual(step.env, { "?": String(code) });
    assert.equal(step.exitCode, code);
    if (code === 0) assert.equal(step.stderr, "");
    else {
      assert.equal(step.stdout, "");
      assert.match(step.stderr, /^yq: parse error: .+\n$/);
    }
  }
  if (!existsSync(path("../../kernel/src/cmd/yq.rs")) || !existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"))) {
    t.diagnostic("X2 compares XML bytes and parse errors natively. X6 activates shell replay.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const result = await evaluateCase({ adapter, entry, snapshotsDir });
  assert.equal(result.status, "passed", result.message);
});
