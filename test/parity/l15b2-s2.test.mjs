import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b2-s2");

test("l15b2-s2/03-xml-out", async (t) => {
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l15b2-s2/03-xml-out"]);
  const [entry] = cases;
  const file = join(snapshotsDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(entry.obj.steps.length, 5);
  assert.equal(snap.steps.length, 5);
  assert.deepEqual(snap.fs, {});
  for (const step of snap.steps) {
    assert.deepEqual(step.env, { "?": "0" });
    assert.equal(step.exitCode, 0);
    assert.equal(step.stderr, "");
  }
  if (!existsSync(path("../../kernel/src/cmd/yq.rs")) || !existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"))) {
    t.diagnostic("X2 compares all five XML outputs natively. X6 activates shell replay.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const result = await evaluateCase({ adapter, entry, snapshotsDir });
  assert.equal(result.status, "passed", result.message);
});
