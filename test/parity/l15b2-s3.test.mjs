import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b2-s3");

test("l15b2-s3/04-toml-values", async (t) => {
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.id), ["l15b2-s3/04-toml-values"]);
  const [entry] = cases;
  const file = join(snapshotsDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.equal(entry.obj.steps.length, 6);
  assert.deepEqual(snap.steps.map((s) => s.exitCode), [0, 0, 0, 0, 5, 5]);
  if (!existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"))) {
    t.diagnostic("X3 checks RHS values and error positions natively. X6 activates shell replay.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const result = await evaluateCase({ adapter, entry, snapshotsDir });
  assert.equal(result.status, "passed", result.message);
});
