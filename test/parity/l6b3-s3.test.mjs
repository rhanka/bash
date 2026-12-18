import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runCase } from "../../harness/parity/run.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const dir = fileURLToPath(new URL("../cases/l6b3-s3", import.meta.url));
const { cases, invalid } = loadCases(dir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(c => c.name), [
  "06-state", "07-filter", "90-history-flags", "90-unalias-flags",
  "91-alias-help", "92-unalias-help", "93-history-help",
]);

for (const { id, name, hash, obj } of cases) {
  test(id, async () => {
    const file = join(dir, name + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, id);
    assert.equal(snap.caseHash, hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    const { steps, fs, coverage } = snap;
    assert.equal(steps.length, obj.steps.length);
    const expected = { steps, fs };
    if (coverage) expected.coverage = coverage;

    // B2 replays all of 07 when the help fallback lands.
    if (name === "07-filter") {
      assert.equal(obj.steps.length, 7);
      assert.equal(obj.steps[6].script, "help -s cd");
      expected.steps = steps.slice(0, 6);
    }
    const run = await runCase(adapter, { ...obj, steps: obj.steps.slice(0, expected.steps.length) });
    assert.equal(run.outcome, "ok", JSON.stringify(run.defect));
    if (name === "90-history-flags") {
      // V45 is exactly one missing flag hit immediately after the builtin.
      assert.deepEqual(coverage.slice(3, 5), ["bash:builtin:history", "cmd:flag:history:-c"]);
      assert.notDeepEqual(run.result.coverage, coverage);
      assert.ok(!run.result.coverage.includes("cmd:flag:history:-c"));
      expected.coverage = coverage.toSpliced(4, 1);
    }
    assert.deepEqual(run.result, expected);
  });
}
