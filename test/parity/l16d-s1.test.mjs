import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s1");
const { cases, invalid } = loadCases(casesDir);
const source = readFileSync(path("../../kernel/src/cmd/parts/rg_args.rs"), "utf8");

test("L16d S1 has both recorded cases", (t) => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((c) => c.name), ["01-options", "02-types"]);
  if (!COMMAND_NAMES.includes("rg")) t.diagnostic("Native rg_args tests cover parsing until R5 registers rg.");
});

for (const entry of cases) {
  test(entry.id + " hash and listing bytes", () => {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.steps.length, entry.obj.steps.length);
    const name = entry.name === "01-options" ? "HELP" : "TYPE_LIST";
    assert.ok(source.includes(`pub const ${name}: &str = "${snap.steps[0].stdout}";`));
  });
}

if (COMMAND_NAMES.includes("rg")) {
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16d-s1.json"),
  });
}
