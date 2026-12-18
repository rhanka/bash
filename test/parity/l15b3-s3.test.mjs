import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { evaluateCase } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const snapshotsDir = path("../cases/l15b3-s3");

const { cases, invalid } = loadCases(snapshotsDir);

test("I3 covers pinned CSV output and field regressions", () => {
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(({ id, obj }) => [id, obj.steps.length]), [
    ["l15b3-s3/05-csv-out", 5],
    ["l15b3-s3/07-csv-fields", 19],
  ]);
});

for (const entry of cases) test(entry.id, async (t) => {
  const file = join(snapshotsDir, `${entry.snapRel}.snap.json`);
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.steps.length, entry.obj.steps.length);
  assert.deepEqual(snap.fs, {});
  for (const step of snap.steps) assert.deepEqual(step.env, { "?": String(step.exitCode) });

  if (!existsSync(path("../../kernel/src/cmd/yq.rs")) ||
      !existsSync(path("../../kernel/src/cmd/parts/y_ic.rs"))) {
    t.diagnostic("Native replay in y_csv_out::tests until Y7 and I4 link CSV output.");
    return;
  }
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  const outcome = await evaluateCase({ adapter, entry, snapshotsDir, exclusions: {} });
  assert.equal(outcome.status, "passed", outcome.message);
});
