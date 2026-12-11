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
    // -c/-o moved to a follow-up slice (spec 2.2 relief valve); recorded snapshots stay for that slice.
    "l9a1/s3-12-sort-flag-c": "deferred-c-o-follow-up",
    "l9a1/s3-15-sort-flag-o": "deferred-c-o-follow-up",
    "l9a1/s3-16-sort-long-options": "deferred-c-o-follow-up",
    "l9a1/s3-17-sort-clusters-attached": "deferred-c-o-follow-up",
    "l9a1/s3-22-sort-check-forms": "deferred-c-o-follow-up",
    "l9a1/s3-25-sort-err-file": "deferred-c-o-follow-up",
    "l9a1/s3-27-sort-lenient-options": "deferred-c-o-follow-up",
    "l9a1/s3-28-sort-help": "deferred-c-o-follow-up",
    "l9a1/s3-31-sort-limit-output-size": "deferred-c-o-follow-up",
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

test("l9a1/s3-35-div-sort-unique (P-L9a1-3): unique keeps first of each key run", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "B 1\nb 1\na 01\na 1\na 1\n";
  await assertSteps(bash, [
    ["sort -u -f", "a 01\na 1\nB 1\n"],
    ["sort -u -n", "B 1\n"],
    ["sort -u -k 2,2", "a 01\nB 1\n"],
  ], stdin);
});

test("l9a1/s3-36-div-sort-numeric (P-L9a1-3): exact decimal comparison", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "1e3\n+5\n3\n99999999999999999999\n100000000000000000000\n0.10\n0.9\n-0\n 7\n1,5\n0x10\n";
  const forward = "+5\n-0\n0x10\n0.10\n0.9\n1,5\n1e3\n3\n 7\n99999999999999999999\n100000000000000000000\n";
  const backward = "100000000000000000000\n99999999999999999999\n 7\n3\n1e3\n1,5\n0.9\n0.10\n0x10\n-0\n+5\n";
  await assertSteps(bash, [
    ["sort -n", forward],
    ["sort -n -r", backward],
  ], stdin);
});

test("l9a1/s3-37-div-sort-human (P-L9a1-3): unit ranks, lowercase m unrecognized", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "1K\n1023\n0.5G\n2k\n-1K\n-1\n1M\n3m\n0K\n1Ki\n";
  const forward = "-1K\n-1\n0K\n3m\n1023\n1K\n1Ki\n2k\n1M\n0.5G\n";
  const backward = "0.5G\n1M\n2k\n1Ki\n1K\n1023\n3m\n0K\n-1\n-1K\n";
  await assertSteps(bash, [
    ["sort -h", forward],
    ["sort -h -r", backward],
  ], stdin);
});

test("l9a1/s3-38-div-sort-month (P-L9a1-3): month prefixes, folded case", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "March\nJAN\njan\nma\n  feb\ndecember\n3\n\n";
  const forward = "\n3\nma\nJAN\njan\n  feb\nMarch\ndecember\n";
  const backward = "december\nMarch\n  feb\njan\nJAN\nma\n3\n\n";
  await assertSteps(bash, [
    ["sort -M", forward],
    ["sort -M -r", backward],
  ], stdin);
});

test("l9a1/s3-39-div-sort-version (P-L9a1-3): GNU version order", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "a1\na01\na.b\na~\n1.10\n1.9\n1.9a\nv1.tar.gz\nv1.2.tar.gz\n.hid\n\nfile10\nfile9\n";
  const forward = "\n.hid\n1.9\n1.9a\n1.10\na~\na.b\na01\na1\nfile9\nfile10\nv1.tar.gz\nv1.2.tar.gz\n";
  const backward = "v1.2.tar.gz\nv1.tar.gz\nfile10\nfile9\na1\na01\na.b\na~\n1.10\n1.9a\n1.9\n.hid\n\n";
  await assertSteps(bash, [
    ["sort -V", forward],
    ["sort -V -r", backward],
  ], stdin);
});

test("l9a1/s3-40-div-sort-input (P-L9a1-9): dash operand and per-operand lines", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: "/w",
    files: { "/w/s1.txt": "a\nc\ne\n", "/w/s2.txt": "b\nd" },
  });
  const stdin = "q\np\n";
  await assertSteps(bash, [
    ["sort - s1.txt", "a\nc\ne\np\nq\n"],
    ["sort s1.txt -", "a\nc\ne\np\nq\n"],
    ["sort s2.txt s1.txt", "a\nb\nc\nd\ne\n"],
    ["sort -u s2.txt s2.txt", "b\nd\n"],
  ], stdin);
});

test("l9a1/s3-41-div-sort-bytes (P-L9a1-2): non-UTF-8 bytes preserved unchanged", async () => {
  const bin = Buffer.from([0xff, 0x61, 0x0a, 0xfe, 0x62, 0x0a]);
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w", files: { "/w/bin.txt": bin } });
  let r = await bash.exec("sort bin.txt > s.out; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["0\n", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/s.out")), Buffer.from([0xfe, 0x62, 0x0a, 0xff, 0x61, 0x0a]));

  r = await bash.exec("sort -r bin.txt > r.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/r.out")), Buffer.from([0xff, 0x61, 0x0a, 0xfe, 0x62, 0x0a]));

  r = await bash.exec("sort -u bin.txt bin.txt > u.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/u.out")), Buffer.from([0xfe, 0x62, 0x0a, 0xff, 0x61, 0x0a]));
});
