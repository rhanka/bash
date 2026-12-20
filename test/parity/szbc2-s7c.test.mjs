// SZ-BC2 S7c oracle parity replay. Coverage note (V45, same as l6b1-s4.test.mjs):
// the recorded snapshot carries one `cmd:flag:history:-c` hit from the reference,
// whereas `history` is a fiber builtin with no such feature id in the table.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { compare, formatDiffs } from "../../harness/parity/compare.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const casesDir = fileURLToPath(new URL("../cases/szbc2-s7c", import.meta.url));
const { cases, invalid } = loadCases(casesDir);
assert.deepEqual(invalid, [], "invalid szbc2-s7c cases");

for (const entry of cases) {
  test(entry.id, async () => {
    const snap = JSON.parse(readFileSync(join(casesDir, `${entry.name}.snap.json`), "utf8"));
    assert.equal(snap.caseHash, entry.hash, `stale snapshot for ${entry.id}`);
    const filtered = snap.coverage.filter((f) => f !== "cmd:flag:history:-c");
    assert.equal(snap.coverage.length - filtered.length, 1, "expected 1 V45 hit");
    const run = await runCase(adapter, entry.obj);
    assert.equal(run.error, undefined);
    const diffs = compare({ steps: snap.steps, fs: snap.fs, coverage: filtered }, run.result);
    assert.equal(diffs.length, 0, formatDiffs(diffs));
  });
}
