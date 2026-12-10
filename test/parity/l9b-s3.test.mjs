// L9b S3 parity replay (strict cases) + direct Group D assertions (05, 08, 10, 11, 16, 18, 22, 23).
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b-s3");
const reportPath = path("../../tmp/parity-report-l9b-s3.json");
const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s3/05-uniq-operands": "P-L9b-4",
    "l9b-s3/08-tac-multi": "P-L9b-5",
    "l9b-s3/10-rev-text-vs-bytes": "P-L9b-7",
    "l9b-s3/11-rev-operands": "P-L9b-6",
    "l9b-s3/16-nl-operands": "P-L9b-6",
    "l9b-s3/18-paste-delims": "P-L9b-8",
    "l9b-s3/22-limits-input": "S-L9b-2 sandbox aggregate input limit",
    "l9b-s3/23-uniq-non-ascii-fold": "uniq -i folds ASCII only; reference folds non-ASCII (spec 5.13 unverified row)",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9b-s3 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

async function runCaseDirect(caseFile, expectedSteps) {
  const obj = JSON.parse(readFileSync(path(`../cases/l9b-s3/${caseFile}`), "utf8"));
  const files = {};
  for (const [k, v] of Object.entries(obj.files ?? {})) {
    files[k] = typeof v === "string" ? v : Buffer.from(v.base64, "base64");
  }
  const bash = new Bash({
    executionLimitProfile: "normal",
    ...(obj.engine?.executionLimits ? { executionLimits: obj.engine.executionLimits } : {}),
    cwd: obj.cwd ?? "/home/user",
    files,
  });
  for (let i = 0; i < obj.steps.length; i++) {
    const step = obj.steps[i];
    const r = await bash.exec(step.script, step.stdin !== undefined ? { stdin: step.stdin } : {});
    const [out, err = "", code = 0] = expectedSteps[i];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${obj.id} step ${i}: ${step.script}`);
  }
}

// Step 5 (`uniq dup.txt d`): the kernel VFS literal key map lets a write to a
// directory path succeed (spec 2.5), so no write diagnostic is reachable here.
test("l9b-s3/05-uniq-operands (P-L9b-4)", () => runCaseDirect("05-uniq-operands.case.json", [
  ["", "", 0], ["a\nb\na\nc\nb\n"], ["", "uniq: extra operand 'c'\n", 1], ["", "", 0],
  ["a\nb\na\nc\nb\n"], ["", "", 0], ["", "", 0],
  ["x\n"], ["", "uniq: nope.txt: No such file or directory\n", 1],
]));

test("l9b-s3/08-tac-multi (P-L9b-5)", () => runCaseDirect("08-tac-multi.case.json", [
  ["f1d\nf1c\nf1b\nf1a\nf2b\nf2a\n"],
  ["f1d\nf1c\nf1b\nf1a\nf2b\nf2a\n", "tac: nope.txt: No such file or directory\n", 1],
  ["f1d\nf1c\nf1b\nf1a\n", "tac: -s: No such file or directory\ntac: :: No such file or directory\n", 1],
  ["f1d\nf1c\nf1b\nf1a\n", "tac: --: No such file or directory\n", 1],
  ["", "tac: nope.txt: No such file or directory\n", 1],
]));

// The recorded steps pipe through `base64` (slice S2, not on this base), so the
// same byte claims are asserted raw: scalar order on text, byte preservation
// (7 bytes in, 7 bytes out, exact round trip) on bytes, CR ordinary.
test("l9b-s3/10-rev-text-vs-bytes (P-L9b-7)", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: "/home/user",
    files: { "/home/user/comb.txt": "éx\n", "/home/user/bin.dat": Buffer.from("Yf9iCmOACg==", "base64"), "/home/user/crlf.txt": "ab\r\ncd\r\n" },
  });
  for (const [script, out] of [
    ["rev comb.txt", "x́e\n"],
    ["rev bin.dat", "bÿa\nc\n"],
    ["rev bin.dat | rev", "aÿb\nc\n"],
    ["rev bin.dat | wc -c", "7\n"],
    ["rev crlf.txt", "\rba\n\rdc\n"],
  ]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, "", 0], script);
  }
});

test("l9b-s3/11-rev-operands (P-L9b-6)", () => runCaseDirect("11-rev-operands.case.json", [
  ["", "rev: nope.txt: No such file or directory\n", 1],
  ["a1f\nb1f\nc1f\nd1f\n", "rev: nope.txt: No such file or directory\n", 1],
  ["", "rev: invalid option -- 'x'\n", 1],
  ["a1f\nb1f\nc1f\nd1f\na2f\nb2f\n"],
  ["a1f\nb1f\nc1f\nd1f\n"],
]));

test("l9b-s3 rev scan rows pinned by probe", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/home/user", files: { "/home/user/f1.txt": "ab\ncd\n" } });
  for (const [script, out, err, code] of [
    ["rev -xy f1.txt", "", "rev: invalid option -- 'xy'\n", 1],
    ["rev -- -x", "", "rev: -x: No such file or directory\n", 1],
    ["rev -- f1.txt", "ba\ndc\n", "", 0],
  ]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});

test("l9b-s3/16-nl-operands (P-L9b-6)", () => runCaseDirect("16-nl-operands.case.json", [
  ["     1\tf1a\n     2\tf1b\n     3\tf1c\n     4\tf1d\n     5\tf2a\n     6\tf2b\n", "nl: nope.txt: No such file or directory\n", 1],
  ["", "nl: nope.txt: No such file or directory\n", 1],
]));

test("l9b-s3/18-paste-delims (P-L9b-8)", () => runCaseDirect("18-paste-delims.case.json", [
  ["f1a,f2a\nf1b,f2b\nf1c,\nf1d,\n"], ["f1a,f2a\nf1b,f2b\nf1c,\nf1d,\n"], ["f1af2a\nf1bf2b\nf1c\nf1d\n"],
  ["f1a,f2a\nf1b,f2b\nf1c,\nf1d,\n"], ["f1a\nf2a\nf1b\nf2b\nf1c\n\nf1d\n\n"], ["f1a\tf2a\nf1b\tf2b\nf1c\t\nf1d\t\n"],
  ["f1a\\f2a\nf1b\\f2b\nf1c\\\nf1d\\\n"], ["f1af2a\nf1bf2b\nf1c\nf1d\n"],
  ["f1a,f2a:f1a\nf1b,f2b:f1b\nf1c,:f1c\nf1d,:f1d\n"], ["f1aéf2a\nf1béf2b\nf1cé\nf1dé\n"],
]));

test("l9b-s3/22-limits-input (sandbox row)", () => runCaseDirect("22-limits-input.case.json", [
  ["", "bash: uniq: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: tac: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: rev: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: nl: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: paste: aggregate input size limit exceeded (12 bytes)\n", 126],
]));

test("l9b-s3 repeated execs incl. failures stay stable in one shell", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    cwd: "/home/user",
    files: { "/home/user/dup.txt": "a\na\nb\n", "/home/user/f1.txt": "f1a\nf1b\n", "/home/user/f2.txt": "f2a\n" },
  });
  for (let i = 0; i < 30; i++) {
    for (const [script, out, err, code] of [
      ["uniq dup.txt", "a\nb\n", "", 0],
      ["tac f1.txt", "f1b\nf1a\n", "", 0],
      ["rev f1.txt", "a1f\nb1f\n", "", 0],
      ["nl f2.txt", "     1\tf2a\n", "", 0],
      ["paste f1.txt f2.txt", "f1a\tf2a\nf1b\t\n", "", 0],
      ["uniq nope.txt", "", "uniq: nope.txt: No such file or directory\n", 1],
      ["paste nope.txt", "", "paste: nope.txt: No such file or directory\n", 1],
    ]) {
      const r = await bash.exec(script);
      assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${script} iteration ${i}`);
    }
  }
  const limited = new Bash({
    executionLimitProfile: "normal",
    executionLimits: { maxInputBytes: 4, maxStringLength: 1048576 },
    cwd: "/home/user",
    files: { "/home/user/dup.txt": "a\na\nb\n" },
  });
  for (let i = 0; i < 10; i++) {
    const r = await limited.exec("uniq dup.txt");
    assert.deepEqual([r.stdout, r.exitCode], ["", 126], `limited iteration ${i}`);
  }
  const after = await bash.exec("uniq dup.txt");
  assert.equal(after.stdout, "a\nb\n");
});

test("l9b-s3 restricted shell returns only the granted new name", () => {
  const bash = new Bash({ commands: ["uniq"] });
  assert.deepEqual(bash.getCommandNames(), ["uniq"]);
});

test("l9b-s3/23-uniq-non-ascii-fold (ASCII-only fold)", () => runCaseDirect("23-uniq-non-ascii-fold.case.json", [
  ["É\né\n"], ["É\né\n"],
]));
