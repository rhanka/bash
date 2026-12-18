import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const snapshotsDir = fileURLToPath(new URL("../cases/l15b1-s6", import.meta.url));
const { cases, invalid } = loadCases(snapshotsDir);
const registered = existsSync(new URL("../../kernel/src/cmd/yq.rs", import.meta.url));

test("Y6 includes the original and review oracle pairs", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name }) => name), ["11-edit", "12-json", "90-yq-flags", "91-boundaries"]);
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
    if (entry.name === "90-yq-flags") {
      assert.deepEqual(snap.coverage.filter((hit) => hit.startsWith("cmd:flag:yq:")),
        ["-o", "-i", "-r", "-c", "-s"].map((flag) => "cmd:flag:yq:" + flag));
    }
    if (!registered) {
      t.diagnostic("Y6 checks document I/O natively. Shell replay starts at Y7 registration.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
