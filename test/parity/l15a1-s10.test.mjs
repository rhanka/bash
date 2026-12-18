import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { standardNames } from "../registry/index.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l15a1-s10");

test("jq groups 34–41 have current just-bash 3.6.0 snapshots", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  const ids = new Set();
  for (const entry of cases) {
    const snap = JSON.parse(readFileSync(`${casesDir}/${entry.snapRel}.snap.json`, "utf8"));
    ids.add(entry.snapRel.slice(0, 2));
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.equal(snap.status, "recorded");
    assert.equal(snap.engine.name, "just-bash");
    assert.equal(snap.engine.version, "3.6.0");
    assert.equal(snap.steps.length, entry.obj.steps.length);
  }
  assert.deepEqual([...ids].sort(), ["34", "35", "36", "37", "38", "39", "40", "41"]);
});

if (standardNames.includes("jq")) {
  for (const lot of ["l15a1-s1", "l15a1-s10"]) {
    defineParityTests({
      adapter,
      casesDir: path(`../cases/${lot}`),
      snapshotsDir: path(`../cases/${lot}`),
      exclusions: path("./exclusions.json"),
      reportPath: path(`../../tmp/parity-report-${lot}.json`),
    });
  }
} else {
  test.skip("jq runtime replay awaits WASM linkage of the S9 evaluator");
}
