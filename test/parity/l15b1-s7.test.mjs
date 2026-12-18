import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (rel) => fileURLToPath(new URL(rel, import.meta.url));
const active = name => existsSync(path(`../../kernel/src/cmd/parts/${name}.rs`));
const xt = active("y_xt"), ic = active("y_ic");

function reachable({ script }) {
  if (/\.(csv|tsv|ini)$/.test(script)) return ic;
  if (/\.(xml|toml)$/.test(script)) return xt;
  return true;
}

for (const row of [1, 2, 3, 4, 5, 6, 7, 8]) {
  const snapshotsDir = path(`../cases/l15b1-s${row}`);
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  if (row === 7) assert.deepEqual(cases.map(c => c.name), [
    "13-stream", "15-comments", "16-null-inplace", "17-front-slurp",
  ]);
  for (const entry of cases) test(entry.id, async (t) => {
    const { name } = entry;
    const file = `${snapshotsDir}/${name}.snap.json`;
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.case, entry.id);
    assert.equal(snap.steps.length, entry.obj.steps.length);
    if (row === 1 && !(xt && ic) && ["02-auto", "05-labels"].includes(name)) {
      const steps = entry.obj.steps.filter(reachable);
      if (!steps.length) return t.skip("All label cases need XML or CSV");
      t.diagnostic(`Replaying ${steps.length}/${snap.steps.length} steps with the available formats`);
      const { result } = await runCase(adapter, { ...entry.obj, steps });
      assert.deepEqual(result.steps, snap.steps.filter((_, i) => reachable(entry.obj.steps[i])));
      assert.deepEqual(result.fs, snap.fs);
      return;
    }
    const outcome = await evaluateCase({ adapter, entry, snapshotsDir });
    assert.equal(outcome.status, "passed", outcome.message);
  });
}
