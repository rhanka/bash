// L9a-1 slice S3 parity replay + direct Group D divergence assertions (cases 32-41).
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9a1");
const reportPath = path("../../tmp/parity-report-l9a1-s3.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9A1_S3_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9a1/s3-32-div-sort-collation": "S-L9a1-1",
    "l9a1/s3-33-div-sort-key-span": "P-L9a1-3",
    "l9a1/s3-34-div-sort-key-options": "P-L9a1-3",
    "l9a1/s3-35-div-sort-unique": "P-L9a1-3",
    "l9a1/s3-36-div-sort-numeric": "P-L9a1-3",
    "l9a1/s3-37-div-sort-human": "P-L9a1-3",
    "l9a1/s3-38-div-sort-month": "P-L9a1-3",
    "l9a1/s3-39-div-sort-version": "P-L9a1-3",
    "l9a1/s3-40-div-sort-input": "P-L9a1-9",
    "l9a1/s3-41-div-sort-bytes": "P-L9a1-2",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => c.name.startsWith("s3-"));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9A1_S3_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9a1 parity report (s3)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

async function assertSteps(bash, pairs, stdin) {
  for (const [script, stdout, stderr = "", exitCode = 0] of pairs) {
    const r = await bash.exec(script, stdin === undefined ? {} : { stdin });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, stderr, exitCode], script);
  }
}

test("l9a1/s3-32-div-sort-collation (S-L9a1-1): byte collation, GNU values", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: "/w",
    files: { "/w/mix.txt": "b\nA\na\nB\n_x\n-y\n10\n9\n Z\n~\n" },
  });
  const stdin = "é\ne\nz\nÉ\na b\nab\na-b\naB\n";
  await assertSteps(bash, [
    ["sort mix.txt", " Z\n-y\n10\n9\nA\nB\n_x\na\nb\n~\n"],
    ["sort -r mix.txt", "~\nb\na\n_x\nB\nA\n9\n10\n-y\n Z\n"],
    ["sort -f mix.txt", " Z\n-y\n10\n9\nA\na\nB\nb\n_x\n~\n"],
    ["sort", "a b\na-b\naB\nab\ne\nz\nÉ\né\n"],
    ["sort -d mix.txt", "~\n Z\n10\n9\nA\nB\na\nb\n_x\n-y\n"],
  ], stdin);
});

test("l9a1/s3-33-div-sort-key-span (P-L9a1-3): GNU key spans", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "x  b 10\ny a 9\nz a 10\n w c 9\n";
  await assertSteps(bash, [
    ["sort -k 2", "x  b 10\nz a 10\ny a 9\n w c 9\n"],
    ["sort -k 2,2", "x  b 10\ny a 9\nz a 10\n w c 9\n"],
    ["sort -k 2,2b", "x  b 10\ny a 9\nz a 10\n w c 9\n"],
    ["sort -k 2.1,2.1", " w c 9\nx  b 10\ny a 9\nz a 10\n"],
    ["sort -k 2.2,2.2", "x  b 10\ny a 9\nz a 10\n w c 9\n"],
  ], stdin);
});

test("l9a1/s3-34-div-sort-key-options (P-L9a1-3): per-key options, global -r on last resort", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: "/w",
    files: { "/w/k.txt": "bob 30 nyc\namy 25 sfo\ncal 12 atl\ndan 9 nyc\neve 30 atl\n" },
  });
  await assertSteps(bash, [
    ["sort -k 2,2n -r k.txt", "dan 9 nyc\ncal 12 atl\namy 25 sfo\neve 30 atl\nbob 30 nyc\n"],
    ["sort -r -k 2,2n k.txt", "dan 9 nyc\ncal 12 atl\namy 25 sfo\neve 30 atl\nbob 30 nyc\n"],
    ["sort -n -k 2,2r k.txt", "dan 9 nyc\nbob 30 nyc\neve 30 atl\namy 25 sfo\ncal 12 atl\n"],
  ]);
});
