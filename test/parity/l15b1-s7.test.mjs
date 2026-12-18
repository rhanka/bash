import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (rel) => fileURLToPath(new URL(rel, import.meta.url));
const registered = existsSync(path("../../kernel/src/cmd/yq.rs"));
const mixed = ["y_xt", "y_ic"].every((name) => existsSync(path(`../../kernel/src/cmd/parts/${name}.rs`)));

for (const row of registered ? [1, 2, 3, 4, 5, 6, 7, 8] : [7]) {
  const snapshotsDir = path(`../cases/l15b1-s${row}`);
  const { cases, invalid } = loadCases(snapshotsDir);
  assert.deepEqual(invalid, []);
  if (row === 7) assert.deepEqual(cases.map(c => c.name), ["13-stream"]);
  for (const entry of cases) test(entry.id, async (t) => {
    const { name } = entry;
    const snap = JSON.parse(readFileSync(`${snapshotsDir}/${name}.snap.json`, "utf8"));
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.case, entry.id);
    assert.equal(snap.steps.length, entry.obj.steps.length);
    if (!registered) {
      t.diagnostic("Validated the recording only. Shell replay requires yq registration.");
      return;
    }
    const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
    if (row === 1 && !mixed && ["02-auto", "05-labels"].includes(name)) {
      if (name === "05-labels") return t.diagnostic("All label cases need XML or CSV.");
      t.diagnostic("Checking JSON and fallback YAML until both format groups are registered.");
      const { runCase } = await import("../../harness/parity/run.mjs");
      const steps = [entry.obj.steps.at(0), entry.obj.steps.at(-1)];
      const { result } = await runCase(adapter, { ...entry.obj, steps });
      assert.deepEqual(result.steps, [snap.steps.at(0), snap.steps.at(-1)]);
      assert.deepEqual(result.fs, snap.fs);
      return;
    }
    const outcome = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: {} });
    assert.equal(outcome.status, "passed", outcome.message);
  });
}
