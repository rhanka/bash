// Y1 exercises the recorded arguments in cmd::parts::y_format::tests.
// Mixed-format cases also need both additional groups to be linked.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b1-s1");
const { cases, invalid } = loadCases(snapshotsDir);
const registered = existsSync(path("../../kernel/src/cmd/yq.rs"));
const mixed = ["y_xt", "y_ic"].every((group) =>
  existsSync(path(`../../kernel/src/cmd/parts/${group}.rs`)));

test("Y1 has all recorded case groups", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.name), [
    "01-formats", "02-auto", "03-options", "04-operands", "05-labels",
  ]);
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
    if (!registered || (["02-auto", "05-labels"].includes(entry.name) && !mixed)) {
      t.diagnostic("Native scanner coverage only. Shell replay requires " +
        (!registered ? "yq registration." : "both XML/TOML and INI/CSV dispatchers."));
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
