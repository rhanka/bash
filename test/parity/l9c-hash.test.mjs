// Parity replay of the l9c-hash cases (spec spec/lots/L9c-hash.md): `md5sum`, `sha1sum` and
// `sha256sum` registered on the L8b digests, their data mode, their check mode and the option
// grammar, all recorded from the reference adapter. No case needs an exclusion.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const CASES = path("../cases/l9c-hash");

test("recorded snapshots are current", () => {
  const { cases, invalid } = loadCases(CASES);
  assert.deepEqual(invalid.map((i) => i.message), [], "invalid case files");
  assert.notEqual(cases.length, 0, "no case files");
  for (const entry of cases) {
    const file = join(CASES, `${entry.snapRel}.snap.json`);
    const snap = JSON.parse(readFileSync(file, "utf8"));
    assert.equal(snap.case, entry.id, `${entry.id}: snapshot case`);
    assert.equal(snap.caseHash, entry.hash, `${entry.id}: stale snapshot, re-record it`);
    assert.equal(snap.status, "recorded", `${entry.id}: snapshot status`);
    assert.equal(snap.engine.name, "just-bash", `${entry.id}: recorded engine`);
    assert.equal(snap.steps.length, entry.obj.steps.length, `${entry.id}: one snapshot per step`);
  }
});

defineParityTests({
  adapter,
  casesDir: CASES,
  snapshotsDir: CASES,
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9c-hash.json"),
});
