import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s4");
const { cases, invalid } = loadCases(casesDir);

test("L16d S4 covers all output and count probes", (t) => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id, obj }) => [id, obj.steps.length]), [
    ["l16d-s4/07-output", 9],
    ["l16d-s4/08-counts", 10],
  ]);
  if (!COMMAND_NAMES.includes("rg")) {
    t.diagnostic("Native rg_lines tests exercise the text sink until R5 registers rg.");
  }
});

for (const entry of cases) {
  test(entry.id + " has a matching just-bash recording", () => {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.deepEqual(snap.fs, {});
    assert.equal(snap.steps.length, entry.obj.steps.length);
    for (const step of snap.steps) {
      assert.equal(step.stderr, "");
      assert.deepEqual(step.env, { "?": String(step.exitCode) });
    }
  });
}

if (COMMAND_NAMES.includes("rg")) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16d-s4.json"),
  });
}
