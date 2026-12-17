import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (rel) => fileURLToPath(new URL(rel, import.meta.url));
const snapshotsDir = path("../cases/l15b2-s5");

test("l15b2-s5/06-toml-out", async (t) => {
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id }) => id), ["l15b2-s5/06-toml-out"]);
  const [entry] = cases;
  const file = path("../cases/l15b2-s5/06-toml-out.snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.equal(entry.obj.steps.length, 5);
  assert.equal(snap.steps.length, 5);
  assert.deepEqual(snap.fs, {});
  for (const step of snap.steps) {
    assert.equal(step.exitCode, 0);
    assert.equal(step.stderr, "");
    assert.deepEqual(step.env, { "?": "0" });
  }
  if (!existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"))) {
    t.diagnostic("X5 checks all five stdout values in pinned_toml_output. X6 enables shell replay.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const result = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: path("./exclusions.json") });
  assert.equal(result.status, "passed", result.message);
});
