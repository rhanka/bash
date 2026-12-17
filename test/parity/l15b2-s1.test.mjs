// X1 compares the decoded roots through jq's JSON writer in y_xml::tests.
// X6 enables strict shell replay when the dispatcher and command are linked.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b2-s1");
const { cases, invalid } = loadCases(snapshotsDir);
const linked = existsSync(path("../../kernel/src/cmd/yq.rs")) &&
  existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"));

test("X1 covers the XML input groups and review regressions", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id, obj }) => [id, obj.steps.length]), [
    ["l15b2-s1/01-xml", 7], ["l15b2-s1/02-attributes", 4],
    ["l15b2-s1/03-values", 9],
    ["l15b2-s1/04-segments", 9],
    ["l15b2-s1/05-loose-attributes", 8],
    ["l15b2-s1/06-delimiters", 8],
  ]);
});

for (const entry of cases) {
  test(entry.id, async (t) => {
    const file = join(snapshotsDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    assert.deepEqual(snap.fs, {});
    for (const step of snap.steps) {
      assert.deepEqual(step.env, { "?": "0" });
      assert.equal(step.exitCode, 0);
      assert.equal(step.stderr, "");
    }
    if (!linked) {
      t.diagnostic("XML codec covered natively. Shell replay awaits yq and X6.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    const result = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(result.status, "passed", result.message);
  });
}
