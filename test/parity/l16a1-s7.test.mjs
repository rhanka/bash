import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COMMAND_NAMES } from "../../dist/js/kernel/commands.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s7");
const { cases, invalid } = loadCases(casesDir);

test("A7 tar fixtures cover grammar, selection and the flag pipeline", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ name }) => name), ["22-grammar", "23-selection", "90-tar-flags"]);
  if (existsSync(path("../../kernel/src/cmd/tar.rs"))) assert.ok(COMMAND_NAMES.includes("tar"));
});

for (const entry of cases) {
  test(entry.id + " matches the pinned oracle hash and statuses", () => {
    const file = path("../cases/l16a1-s7/" + entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.steps.length, entry.obj.steps.length);
    const codes = entry.name === "22-grammar" ? [0, 2, 2, 2, 1, 0, 2, 2, 2] : snap.steps.map(() => 0);
    assert.deepEqual(snap.steps.map((s) => s.exitCode), codes);
    assert.deepEqual(snap.steps.map((s) => s.env["?"]), codes.map(String));
  });
}

// A7 exercises the transformations natively. A13 adds shell and VFS replay.
if (COMMAND_NAMES.includes("tar")) {
  defineParityTests({
    adapter,
    casesDir,
    snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l16a1-s7.json"),
  });
}
