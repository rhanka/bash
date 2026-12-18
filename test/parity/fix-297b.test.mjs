import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/fix-297b");

const csv = existsSync(path("../../kernel/src/cmd/parts/y_ic.rs"));
const toml = existsSync(path("../../kernel/src/cmd/parts/y_xt.rs"));
const registered = existsSync(path("../../kernel/src/cmd/yq.rs"));

test("yq absent results and raised diagnostics match the recorded case", async (t) => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 1);
  const [entry] = cases;
  const file = join(casesDir, `${entry.snapRel}.snap.json`);
  const snapshot = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snapshot.case, entry.id);
  assert.equal(snapshot.caseHash, entry.hash);
  assert.equal(snapshot.status, "recorded");
  assert.deepEqual(snapshot.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snapshot.steps.length, entry.obj.steps.length);

  if (!registered || (csv && toml)) return;
  // y_io::tests::absent_results_and_raised_diagnostics checks all writers
  // directly. An empty result never calls the writer, even for an unlinked format.
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const { result } = await runCase(adapter, entry.obj);
  assert.deepEqual(result.fs, snapshot.fs);
  assert.equal(result.steps.length, snapshot.steps.length);
  let pending = 0;
  for (const [i, { script }] of entry.obj.steps.entries()) {
    const format = script.match(/ -o (csv|toml) '[{\[]/)?.[1];
    if ((format === "csv" && !csv) || (format === "toml" && !toml)) {
      pending++;
      assert.deepEqual(result.steps[i], {
        exitCode: 5, env: { "?": "5" }, stdout: "", stderr: "yq: parse error: unsupported format\n",
      }, script);
    } else {
      assert.deepEqual(result.steps[i], snapshot.steps[i], script);
    }
  }
  t.diagnostic(pending + " writer steps have native parity coverage pending shell dispatch");
});

if (registered && csv && toml) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-fix-297b.json"),
  });
}
