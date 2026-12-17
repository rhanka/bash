// Native Y4 tests render the pinned values before Y7 links the full command.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const snapshotsDir = fileURLToPath(new URL("../cases/l15b1-s4", import.meta.url));
const { cases, invalid } = loadCases(snapshotsDir);
const registered = existsSync(new URL("../../kernel/src/cmd/yq.rs", import.meta.url));

test("Y4 covers rendering, styles and regression cases", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name }) => name), ["07-emit", "08-styles", "08b-render-regressions", "08c-document-tail"]);
});

for (const entry of cases) {
  test(entry.id, async (t) => {
    const file = join(snapshotsDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    if (!registered) {
      t.diagnostic("Native rendering in y_emit. Full shell replay starts at Y7 registration.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
