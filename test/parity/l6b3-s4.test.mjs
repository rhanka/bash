import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const snapshotsDir = fileURLToPath(new URL("../cases/l6b3-s4", import.meta.url));
const { cases, invalid } = loadCases(snapshotsDir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(entry => entry.name), ["08-status", "09-layout"]);

for (const entry of cases) {
  test(entry.id, async () => {
    const result = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: {} });
    assert.equal(result.status, "passed", result.message);
  });
}
