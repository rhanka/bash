// L9b S3 parity replay (strict cases) + direct Group D assertions (08, 10, 11, 16, 22).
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
    "l9b-s3/22-limits-input": "S-L9b-2 sandbox aggregate input limit",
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

test("l9b-s3/05-uniq-operands final fs and negative controls (P-L9b-4)", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal", cwd: "/home/user",
    files: { "/home/user/dup.txt": "a\na\nb\na\nc\nc\nc\nb\n", "/home/user/d/keep": "keep\n", "/home/user/out.txt": "sentinel\nsentinel\nz\n" },
  });
  const filtered = "a\nb\na\nc\nb\n";
  const run = async (script, stdin) => {
    const r = await bash.exec(script, stdin !== undefined ? { stdin } : {});
    return [r.stdout, r.stderr, r.exitCode];
  };
  // OUTPUT overwrites: a second-input reading would keep the sentinel runs.
  assert.deepEqual(await run("uniq dup.txt out.txt"), ["", "", 0]);
  assert.equal(await bash.fs.readFile("/home/user/out.txt"), filtered);
  assert.equal(await bash.fs.readFile("/home/user/dup.txt"), "a\na\nb\na\nc\nc\nc\nb\n");
  // Extra operand: nothing is read or written.
  assert.deepEqual(await run("uniq dup.txt out2.txt extra"), ["", "uniq: extra operand 'extra'\n", 1]);
  assert.equal(await bash.fs.exists("/home/user/out2.txt"), false);
  assert.equal(await bash.fs.readFile("/home/user/out.txt"), filtered);
  // Missing INPUT: OUTPUT is not touched.
  assert.deepEqual(await run("uniq nope.txt newout.txt"), ["", "uniq: nope.txt: No such file or directory\n", 1]);
  assert.equal(await bash.fs.exists("/home/user/newout.txt"), false);
  // `-` as OUTPUT is stdout, never a file named `-`.
  assert.deepEqual(await run("uniq dup.txt -"), [filtered, "", 0]);
  assert.equal(await bash.fs.exists("/home/user/-"), false);
  // In place, then the full 05 sequence's final fs state.
  assert.deepEqual(await run("uniq dup.txt dup.txt"), ["", "", 0]);
  assert.deepEqual(await run("uniq - out.txt", "x\nx\n"), ["", "", 0]);
  assert.deepEqual(await run("uniq dup.txt d"), ["", "", 0]);
  assert.equal(await bash.fs.readFile("/home/user/dup.txt"), filtered);
  assert.equal(await bash.fs.readFile("/home/user/out.txt"), "x\n");
  assert.equal(await bash.fs.readFile("/home/user/d"), filtered);
  assert.equal(await bash.fs.readFile("/home/user/d/keep"), "keep\n");
});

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

test("l9b-s3/16-nl-operands (P-L9b-6)", async () => {
  const obj = JSON.parse(readFileSync(path("../cases/l9b-s3/16-nl-operands.case.json"), "utf8"));
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/home/user", files: { "/home/user/f1.txt": "f1a\nf1b\nf1c\nf1d\n", "/home/user/f2.txt": "f2a\nf2b\n" } });
  const expected = [
    ["     1\tf1a\n     2\tf1b\n     3\tf1c\n     4\tf1d\n     5\tf2a\n     6\tf2b\n", "nl: nope.txt: No such file or directory\n", 1],
    ["", "nl: nope.txt: No such file or directory\n", 1],
  ];
  for (let i = 0; i < obj.steps.length; i++) {
    const r = await bash.exec(obj.steps[i].script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], expected[i], `${obj.id} step ${i}: ${obj.steps[i].script}`);
  }
  assert.equal(await bash.fs.readFile("/home/user/f1.txt"), "f1a\nf1b\nf1c\nf1d\n");
  assert.equal(await bash.fs.readFile("/home/user/f2.txt"), "f2a\nf2b\n");
  assert.deepEqual((await bash.fs.readdir("/home/user")).sort(), ["f1.txt", "f2.txt"]);
});

// Negative controls: every error row prints nothing on stdout, and the
// same shell keeps numbering from a clean counter after each failure.
test("l9b-s3 nl error rows print nothing and leave the shell usable", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/home/user", files: { "/home/user/f1.txt": "f1a\nf1b\n", "/home/user/f2.txt": "f2a\n" } });
  for (const [script, err] of [
    ["nl -x f1.txt", "nl: invalid option -- 'x'\n"],
    ["nl -w 2.5 f1.txt", "nl: invalid line number field width: '2.5'\n"],
    ["nl -v abc f1.txt", "nl: invalid starting line number: 'abc'\n"],
    ["nl --bogus f1.txt", "nl: unrecognized option '--bogus'\n"],
  ]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", err, 1], script);
  }
  for (const [script, out, err, code] of [
    ["nl f1.txt", "     1\tf1a\n     2\tf1b\n", "", 0],
    ["nl nope.txt f2.txt", "     1\tf2a\n", "nl: nope.txt: No such file or directory\n", 1],
    ["nl f2.txt", "     1\tf2a\n", "", 0],
  ]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
  assert.equal(await bash.fs.readFile("/home/user/f1.txt"), "f1a\nf1b\n");
  assert.equal(await bash.fs.exists("/home/user/nope.txt"), false);
});

test("l9b-s3/22-limits-input (sandbox row)", () => runCaseDirect("22-limits-input.case.json", [
  ["", "bash: uniq: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: tac: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: rev: aggregate input size limit exceeded (12 bytes)\n", 126],
  ["", "bash: nl: aggregate input size limit exceeded (12 bytes)\n", 126],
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
      ["tac nope.txt", "", "tac: nope.txt: No such file or directory\n", 1],
      ["uniq nope.txt", "", "uniq: nope.txt: No such file or directory\n", 1],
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

test("l9b-s3/23-uniq-non-ascii-fold (Unicode fold)", () => runCaseDirect("23-uniq-non-ascii-fold.case.json", [
  ["É\n"], ["É\né\n"],
]));

test("l9b-s3/27-uniq-sigma-fold (Final_Sigma)", () => runCaseDirect("27-uniq-sigma-fold.case.json", [
  ["ΑΣ\nΑΣΑ\nΣ\n"], ["ΑΣ\nας\nΑΣΑ\nασα\nΣ\nσ\n"],
]));
