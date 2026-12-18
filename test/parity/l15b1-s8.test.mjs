// Y8 replays the recorded stdin through the native cursors until Y7 registers yq.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

test("l15b1-s8/14-block-strings", async (t) => {
  const snapshotsDir = fileURLToPath(new URL("../cases/l15b1-s8", import.meta.url));
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.id), ["l15b1-s8/14-block-strings"]);
  const [entry] = cases;
  const file = join(snapshotsDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.steps.length, 3);
  assert.equal(snap.steps.length, entry.obj.steps.length);
  if (!existsSync(new URL("../../kernel/src/cmd/yq.rs", import.meta.url))) {
    t.diagnostic("Native coverage in y_block::tests::recorded_block_strings. Shell replay starts at Y7.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const result = await evaluateCase({ adapter, entry, snapshotsDir });
  assert.equal(result.status, "passed", result.message);
});
