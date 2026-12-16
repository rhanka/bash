// L9a-2 S3 parity replay (cases 16, 18) + direct Group D assertions for Case 17 (P-L9b1-2, P-L9b1-16).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const S3_EXCLUSIONS = {
  divergences: {
    ...baseExclusions.divergences,
    "P-L9b1-2, P-L9b1-16": "upstream-defect",
  },
  cases: {
    "l9a2-s3/17-env-replacement-and-isolation": "P-L9b1-2, P-L9b1-16",
    ...baseExclusions.cases,
  },
};

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s3"),
  snapshotsDir: path("../cases/l9a2-s3"),
  exclusions: S3_EXCLUSIONS,
  reportPath: path("../../tmp/parity-report-l9a2-s3.json"),
});

test("l9a2-s3/17-env-replacement-and-isolation (P-L9b1-2, P-L9b1-16)", async () => {
  const c = JSON.parse(readFileSync(path("../cases/l9a2-s3/17-env-replacement-and-isolation.case.json"), "utf8"));
  const snap = JSON.parse(readFileSync(path("../cases/l9a2-s3/17-env-replacement-and-isolation.snap.json"), "utf8"));
  const hits = [];
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: c.cwd,
    env: c.env,
    coverage: { hit: (f) => hits.push(f) },
  });
  const want = [
    "[1]\n", "A=1\n", "", "/work\n", "[]\nparent:outer\n",
    "[child]\ninner:mutated\nafter:outer\n", "[][1]\nmid:[]\nend:orig\n",
    "[]\n", "B=2\nC=3\n", "[][outer]\n",
  ];
  for (let i = 0; i < c.steps.length; i++) {
    const r = await bash.exec(c.steps[i].script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [want[i], "", 0], `step ${i}: ${c.steps[i].script}`);
    assert.deepEqual({ ...r.env }, snap.steps[i].env, `step ${i} env: ${c.steps[i].script}`);
  }
  assert.deepEqual(hits, snap.coverage, "ordered coverage matches the recorded snapshot");
  assert.equal((await bash.exec('export K=1; env -u K sh -c \'echo "[$K]"\'; echo "after:$K"')).stdout, "[]\nafter:1\n");
});
