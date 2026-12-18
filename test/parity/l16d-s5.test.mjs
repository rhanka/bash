import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16d-s5");
test("rg registration includes source acquisition, binary input, multiline statistics and filename modes", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(c => c.name), [
    "09-roots", "10-zip", "18-binary", "19-multiline", "20-filenames", "21-continuations",
  ]);
});

defineParityTests({
  adapter, casesDir, snapshotsDir: casesDir,
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l16d-s5.json"),
});
