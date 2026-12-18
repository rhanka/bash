import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

for (const [slice, names] of [
  [2, ["02-help", "03-topics-usage", "04-topics-brief", "05-topics-full", "90-help-flags", "91-help-path", "92-help-filter"]],
  [3, ["07-filter"]],
  [6, ["13-index"]],
]) {
  const snapshotsDir = fileURLToPath(new URL(`../cases/l6b3-s${slice}`, import.meta.url));
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  if (slice === 2) assert.deepEqual(cases.map(c => c.name), names);
  for (const name of names) {
    const entry = cases.find(c => c.name === name);
    assert.ok(entry, name);
    test(entry.id, async () => {
      const result = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: {} });
      assert.equal(result.status, "passed", result.message);
    });
  }
}
