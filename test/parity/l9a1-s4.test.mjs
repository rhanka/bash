// L9a-1 slice S4 parity replay + direct Group D divergence assertions (P-L9a1-2 tr-bytes,
// P-L9a1-4) for tr. The expr half of S4 (cases s4-24 to s4-37 and s4-42 to s4-46) is deferred
// to a follow-up: tr+expr together exceed the 1200-changed-lines slice cap (spec 2.2).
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
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => /^s4-(0[1-9]|1[0-9]|2[0-3])-/.test(c.name) || c.name.startsWith("s4-38-") || c.name.startsWith("s4-39-") || c.name.startsWith("s4-40-") || c.name.startsWith("s4-41-"));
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

// The expr divergence cases s4-42 to s4-46 move with the deferred expr follow-up.
