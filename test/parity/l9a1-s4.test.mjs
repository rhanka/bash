// L9a-1 slice S4 parity replay + direct Group D divergence assertions for tr
// (P-L9a1-2, P-L9a1-4) and expr (P-L9a1-5, P-L9a1-6, S-L9a1-2).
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
const reportPath = path("../../tmp/parity-report-l9a1-s4.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9A1_S4_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9a1/s4-19-tr-limit-set-length": "adapter defect: readFs lstat hits the host path-length guard at maxStringLength=10; asserted directly below",
    "l9a1/s4-38-div-tr-escapes": "P-L9a1-4",
    "l9a1/s4-39-div-tr-repeat-equiv": "P-L9a1-4",
    "l9a1/s4-40-div-tr-delete-squeeze": "P-L9a1-4",
    "l9a1/s4-41-div-tr-bytes": "P-L9a1-2",
    "l9a1/s4-42-div-expr-integers": "P-L9a1-5",
    "l9a1/s4-43-div-expr-range": "S-L9a1-2",
    "l9a1/s4-44-div-expr-null": "P-L9a1-5",
    "l9a1/s4-45-div-expr-strings": "P-L9a1-5",
    "l9a1/s4-46-div-expr-regex-error": "P-L9a1-6",
    "l9a1/s4-47-div-expr-nested-quantifier": "P-L9a1-6",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => c.name.startsWith("s4-"));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9A1_S4_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9a1 parity report (s4)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

async function checkAll(pairs, options = {}) {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w", ...(options.files ? { files: options.files } : {}) });
  for (const [script, expected] of pairs) {
    const r = await bash.exec(script, options.stdin === undefined ? undefined : { stdin: options.stdin });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [expected[0] ?? "", expected[1] ?? "", 0], script);
  }
  return bash;
}

test("l9a1/s4-19-tr-limit-set-length: expanded SET string-length limit (direct; adapter readFs defect at maxStringLength=10)", async () => {
  const bash = new Bash({
    executionLimitProfile: "normal",
    executionLimits: { maxStringLength: 10 },
    cwd: "/w",
    files: { "/w/in.txt": "Hello, World 123\n" },
  });
  for (const [script, out, err, code] of [
    ["tr a-c x", "xxx\n", "", 0],
    ["tr a-z x", "", "bash: tr: expanded SET exceeds string length limit (10)\n", 126],
    ["tr x a-z", "", "bash: tr: expanded SET exceeds string length limit (10)\n", 126],
    ["tr -d '[:lower:]'", "", "bash: tr: expanded SET exceeds string length limit (10)\n", 126],
    ["tr a-o x < in.txt", "", "bash: tr: expanded SET exceeds string length limit (10)\n", 126],
  ]) {
    const r = await bash.exec(script, { stdin: "abc\n" });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});

test("l9a1/s4-38-div-tr-escapes (P-L9a1-4): octal and letter escapes, ranges over escapes", async () => {
  const tail = " \x07\x08\x0c\x0b\n";
  await checkAll([
    ["tr '\\101' x", [`xBC abc 019${tail}`]],
    ["tr -d '\\141-\\143'", [`ABC  019${tail}`]],
    ["tr '\\a\\b\\f\\v' 1234", ["ABC abc 019 1234\n"]],
    ["tr '\\60-\\71' '#'", [`ABC abc ###${tail}`]],
    ["tr -d '\\7'", ["ABC abc 019 \x08\x0c\x0b\n"]],
    ["tr 'A-\\103' x", [`xxx abc 019${tail}`]],
    ["tr '\\1011' x", [`xBC abc 0x9${tail}`]],
    ["tr -d '\\\\-b'", [`ABC c 019${tail}`]],
  ], { stdin: `ABC abc 019${tail}` });
});

test("l9a1/s4-39-div-tr-repeat-equiv (P-L9a1-4): [c*n] repeats and [=c=] equivalents", async () => {
  await checkAll([
    ["tr abc '[x*]'", ["xxxxxx [=*]\n", ""]],
    ["tr abc '[x*2]y'", ["xxxxyy [=*]\n", ""]],
    ["tr abc 'x[y*]'", ["xxyyyy [=*]\n", ""]],
    ["tr abc 'x[y*010]'", ["xxyyyy [=*]\n", ""]],
    ["tr '[=a=]' x", ["xxbbcc [=*]\n", ""]],
    ["tr -d '[a*2]'", ["bbcc [=*]\n", ""]],
    ["tr -d '[=b=]c'", ["aa [=*]\n", ""]],
  ], { stdin: "aabbcc [=*]\n" });
});

test("l9a1/s4-40-div-tr-delete-squeeze (P-L9a1-4): -d -s squeezes SET2 runs after deletion", async () => {
  await checkAll([
    ["tr -ds b c", ["aacaa\n\n", ""]],
    ["tr -d -s a 'c\\n'", ["bbc\n", ""]],
    ["tr -sd a-b c", ["c\n\n", ""]],
  ], { stdin: "aabbccaa\n\n" });
});

test("l9a1/s4-41-div-tr-bytes (P-L9a1-2): non-UTF-8 bytes preserved, raw-byte SET members", async () => {
  const bin = Buffer.from([0xff, 0x61, 0x0a, 0xfe, 0x62, 0x0a]);
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w", files: { "/w/bin.txt": bin } });
  let r = await bash.exec("tr a b < bin.txt > t.out; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["0\n", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/t.out")), Buffer.from([0xff, 0x62, 0x0a, 0xfe, 0x62, 0x0a]));
  r = await bash.exec("tr -d '\\377' < bin.txt > d.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/d.out")), Buffer.from([0x61, 0x0a, 0xfe, 0x62, 0x0a]));
  r = await bash.exec("tr -cd '\\000-\\177' < bin.txt > c.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/c.out")), Buffer.from([0x61, 0x0a, 0x62, 0x0a]));
  r = await bash.exec("tr '\\376' x < bin.txt > x.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/x.out")), Buffer.from([0xff, 0x61, 0x0a, 0x78, 0x62, 0x0a]));
});

test("l9a1/s4-42-div-expr-integers (P-L9a1-5): strict integer syntax, exact comparisons", async () => {
  const nonInt = ["2\n", "expr: non-integer argument\n"];
  await checkAll([
    ["expr 1a + 1; echo $?", nonInt],
    ["expr ' 1' + 1; echo $?", nonInt],
    ["expr +1 + 1; echo $?", nonInt],
    ["expr 1e3 + 1; echo $?", nonInt],
    ["expr 0x10 + 1; echo $?", nonInt],
    ["expr 1.5 + 1; echo $?", nonInt],
    ["expr 9223372036854775807 - 1", ["9223372036854775806\n"]],
    ["expr 9007199254740993 + 0", ["9007199254740993\n"]],
    ["expr 10 \\< 9a", ["1\n"]],
    ["expr 99999999999999999999 \\< 100000000000000000000", ["1\n"]],
    ["expr 1 = 1.0; echo $?", ["0\n1\n"]],
  ]);
});

test("l9a1/s4-43-div-expr-range (S-L9a1-2): 64-bit range errors and boundaries", async () => {
  const range = ["2\n", "expr: integer result out of range\n"];
  await checkAll([
    ["expr 9223372036854775807 + 1; echo $?", range],
    ["expr 3037000500 \\* 3037000500; echo $?", range],
    ["expr 99999999999999999999 + 1; echo $?", range],
    ["expr -9223372036854775808 - 1; echo $?", range],
    ["expr -9223372036854775808 / -1; echo $?", range],
    ["expr -9223372036854775807 - 1", ["-9223372036854775808\n"]],
    ["expr -9223372036854775808 + 0", ["-9223372036854775808\n"]],
  ]);
});

test("l9a1/s4-44-div-expr-null (P-L9a1-5): null forms, short-circuit evaluation", async () => {
  await checkAll([
    ["expr 00; echo $?", ["00\n1\n"]],
    ["expr -0; echo $?", ["-0\n1\n"]],
    ["expr '' \\| ''; echo $?", ["0\n1\n"]],
    ["expr 0 \\| ''; echo $?", ["0\n1\n"]],
    ["expr 00 \\| 5", ["5\n"]],
    ["expr 5 \\& 00; echo $?", ["0\n1\n"]],
    ["expr 1 \\| 1 / 0; echo $?", ["1\n0\n"]],
    ["expr 0 \\& 1 / 0; echo $?", ["0\n1\n"]],
    ["expr 1 \\| a + 1; echo $?", ["1\n0\n"]],
  ]);
});

test("l9a1/s4-45-div-expr-strings (P-L9a1-5): substr edges, anchored match results", async () => {
  await checkAll([
    ["expr substr hello 0 2; echo $?", ["\n1\n"]],
    ["expr substr hello 2 -1; echo $?", ["\n1\n"]],
    ["expr hello : 'x(.*)'; echo $?", ["\n1\n"]],
    ["expr match hello 'x(.*)'; echo $?", ["\n1\n"]],
    ["expr hello : 'h(x)?'; echo $?", ["\n1\n"]],
    ["expr match hello ell; echo $?", ["0\n1\n"]],
    ["expr xbbb : 'a|bbb'; echo $?", ["0\n1\n"]],
    ["expr match hello 'e(ll)'; echo $?", ["\n1\n"]],
  ]);
});

test("l9a1/s4-46-div-expr-regex-error (P-L9a1-6): fixed invalid-regex diagnostic", async () => {
  const badRe = ["2\n", "expr: Invalid regular expression\n"];
  await checkAll([
    ["expr a : '['; echo $?", badRe],
    ["expr a : 'a{2,1}'; echo $?", badRe],
    ["expr a : '(a'; echo $?", badRe],
    ["expr match a 'a**'; echo $?", badRe],
    ["echo before; expr a : '['; echo after", ["before\nafter\n", "expr: Invalid regular expression\n"]],
  ]);
});

test("l9a1/s4-47-div-expr-nested-quantifier (P-L9a1-6): quantifier after quantifier rejected", async () => {
  const badRe = ["2\n", "expr: Invalid regular expression\n"];
  await checkAll([
    ["expr match a 'a**'; echo $?", badRe],
    ["expr a : 'a**'; echo $?", badRe],
    ["expr match aaa 'a*+'; echo $?", badRe],
    ["expr match aa 'a*{2}'; echo $?", badRe],
  ]);
});

test("l9a1/s4-49-expr-lazy-quantifier: question mark after a quantifier is the lazy marker", async () => {
  await checkAll([
    ["expr match aaa 'a*?'; echo $?", ["0\n1\n"]],
    ["expr match aaa 'a+?'; echo $?", ["1\n0\n"]],
    ["expr match aaa 'a??'; echo $?", ["0\n1\n"]],
    ["expr match aaa 'a*?a'; echo $?", ["1\n0\n"]],
  ]);
});
