// L9b-1 parity replay (S1, S2, S3) + direct Group D divergence assertions (cases 51-58).
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b1");
const reportPath = path("../../tmp/parity-report-l9b1.json");
const ACTIVE_SLICES = new Set(["s1", "s2", "s3"]);

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9B1_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b1/51-div-env-exported-only": "P-L9b1-1, P-L9b1-16",
    "l9b1/52-div-basename-gnu": "P-L9b1-14, P-L9b1-15",
    "l9b1/53-div-head-tail-last-wins": "P-L9b1-3, P-L9b1-4",
    "l9b1/54-div-head-tail-multipliers": "P-L9b1-5",
    "l9b1/55-div-wc-gnu": "P-L9b1-6, P-L9b1-7, P-L9b1-8",
    "l9b1/56-div-cut-order-and-undelimited": "P-L9b1-9, P-L9b1-10",
    "l9b1/57-div-cut-operands-and-invalid-list": "P-L9b1-11, P-L9b1-12",
    "l9b1/58-div-cut-bytes-and-input-limit": "P-L9b1-13, S-L9b1-1",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => (c.obj.tags ?? []).some((t) => ACTIVE_SLICES.has(t)));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9B1_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9b1 parity report (s1, s2, s3)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

async function runCaseSteps(file) {
  const c = JSON.parse(readFileSync(path(`../cases/l9b1/${file}`), "utf8"));
  const hits = [];
  const bash = new Bash({ executionLimitProfile: "normal", files: c.files, cwd: c.cwd, coverage: { hit: (f) => hits.push(f) } });
  const results = [];
  for (const s of c.steps) {
    results.push(await bash.exec(s.script, { env: s.env, replaceEnv: s.replaceEnv }));
  }
  return { results, hits, c };
}

test("l9b1/51-div-env-exported-only & 52-div-basename-gnu (Group D S1)", async () => {
  const { results: r51 } = await runCaseSteps("51-div-env-exported-only.case.json");
  assert.deepEqual(r51.map((r) => [r.stdout, r.stderr, r.exitCode]), [
    ["A=1\nC=3\n", "", 0], ["A=1\nX=5\n", "", 0], ["C=3\nD=4\n", "", 0],
    ["A=1\n[0]\n", "", 0], ["B=2\n[0]\n", "", 0], ["B=2\n", "", 0], ["[0]\n", "", 0],
  ]);
  const { results: r52, hits: h52 } = await runCaseSteps("52-div-basename-gnu.case.json");
  assert.deepEqual(r52.slice(0, 4).map((r) => [r.stdout, r.stderr, r.exitCode]), [
    ["/\n/\n.txt\n.c\n", "", 0], ["a\na\nb\nc\nd\n", "", 0], ["b\0c\0d\0e\0f\0", "", 0], ["-a\n-\n-s\nx\n", "", 0],
  ]);
  assert.deepEqual(r52.slice(4).map((r) => [r.stdout, r.stderr]), [
    [
      "[1]\n[1]\n[1]\n[1]\n[1]\n[1]\n",
      "basename: invalid option -- 'x'\nbasename: invalid option -- 'é'\n" +
      "basename: unrecognized option '--bogus'\nbasename: extra operand 'c'\n" +
      "basename: option requires an argument -- 's'\nbasename: option '--suffix' requires an argument\n",
    ],
  ]);
  assert.ok(h52.includes("cmd:flag:basename:-a") && h52.includes("cmd:flag:basename:-s"));
});

test("l9b1/53-div-head-tail-last-wins (P-L9b1-3, P-L9b1-4)", async () => {
  const { results, hits } = await runCaseSteps("53-div-head-tail-last-wins.case.json");
  assert.deepEqual(results.map((r) => [r.stdout, r.stderr, r.exitCode]), [
    ["l1\n", "", 0], ["l1\n", "", 0], ["l1\n", "", 0], ["b3", "", 0], ["b3", "", 0],
    ["l11\nl12\n", "", 0], ["\nb2\nb3", "", 0], ["b3", "", 0], ["b3", "", 0],
    ["b1\nb2\nb3", "", 0], ["[0]\n", "", 0], ["l12\n", "", 0], ["b3", "", 0],
  ]);
  for (const f of ["cmd:flag:head:-c", "cmd:flag:head:-n", "cmd:flag:head:-v", "cmd:flag:head:-q",
    "cmd:flag:tail:-v", "cmd:flag:tail:-q", "cmd:flag:tail:-n", "cmd:flag:tail:-c"]) {
    assert.ok(hits.includes(f), f);
  }
});

test("l9b1/54-div-head-tail-multipliers (P-L9b1-5)", async () => {
  const { results, c } = await runCaseSteps("54-div-head-tail-multipliers.case.json");
  const k = c.files["/home/user/k.txt"];
  const a = c.files["/home/user/a.txt"];
  const b = c.files["/home/user/b.txt"];
  assert.deepEqual(results.map((r) => [r.stdout, r.stderr, r.exitCode]), [
    [k.slice(0, 512), "", 0], [k.slice(0, 1024), "", 0], [k.slice(0, 1000), "", 0], [k.slice(0, 1024), "", 0],
    [k.slice(-512), "", 0], [a, "", 0], [a, "", 0], [b, "", 0], ["[0]\n", "", 0], ["l", "", 0],
  ]);
});

async function runCaseDirect(caseFile, expectedSteps, wantFlags) {
  const obj = JSON.parse(readFileSync(path(`../cases/l9b1/${caseFile}`), "utf8"));
  const files = {};
  for (const [k, v] of Object.entries(obj.files ?? {})) {
    files[k] = typeof v === "string" ? v : Buffer.from(v.base64, "base64");
  }
  const flags = [];
  const bash = new Bash({
    executionLimitProfile: "normal",
    ...(obj.engine?.executionLimits ? { executionLimits: obj.engine.executionLimits } : {}),
    cwd: obj.cwd ?? "/home/user",
    files,
    coverage: { hit: (f) => { if (f.startsWith("cmd:flag:")) flags.push(f); } },
  });
  for (let i = 0; i < obj.steps.length; i++) {
    const step = obj.steps[i];
    const r = await bash.exec(step.script, step.stdin !== undefined ? { stdin: step.stdin } : {});
    const [out, err = "", code = 0] = expectedSteps[i];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${obj.id} step ${i}: ${step.script}`);
  }
  assert.deepEqual(flags, wantFlags, `${obj.id} coverage`);
}

test("l9b1/55-div-wc-gnu (P-L9b1-6, P-L9b1-7, P-L9b1-8)", () => runCaseDirect("55-div-wc-gnu.case.json", [
  ["4 ws.txt\n"], ["1 4 8 ws.txt\n"], ["14 18 u.txt\n"], [" 1  3 14 18 u.txt\n"],
  ["7 7 bin.dat\n"], ["  1 -\n  0 -\n  1 total\n"], ["  3 -\n 39 a.txt\n  0 -\n 42 total\n"],
], ["cmd:flag:wc:-w", "cmd:flag:wc:-m", "cmd:flag:wc:-c", "cmd:flag:wc:-l", "cmd:flag:wc:-c"]));

test("l9b1/56-div-cut-order-and-undelimited (P-L9b1-9, P-L9b1-10)", () => runCaseDirect("56-div-cut-order-and-undelimited.case.json", [
  ["a\td\n1\t4\nx\t\n"], ["a\tc\td\n1\t3\t4\nx\tz\t\n"], ["ab\nde\n"], ["a\nd\n"], ["abc\ndef\n"],
  ["b\n2\nnotab\n\n\n"], ["c\n3\nnocomma\n\n\n"], ["abc\n"],
], ["cmd:flag:cut:-f", "cmd:flag:cut:-f", "cmd:flag:cut:-c", "cmd:flag:cut:-c", "cmd:flag:cut:-c", "cmd:flag:cut:-f", "cmd:flag:cut:-d", "cmd:flag:cut:-f", "cmd:flag:cut:-d", "cmd:flag:cut:-f"]));

test("l9b1/57-div-cut-operands-and-invalid-list (P-L9b1-11, P-L9b1-12)", () => runCaseDirect("57-div-cut-operands-and-invalid-list.case.json", [
  ["b\nb\nb\na\nd\n"], ["b\nb\nb\na\nd\n[1]\n", "cut: nope: No such file or directory\n"],
  ["b\nb\nb\nx\n"], ["y\n1\n2\n3\n"], ["pre\n[1]\n", "cut: invalid range\n"],
  ["[1]\n", "cut: invalid range\n"], ["[1]\n", "cut: invalid range\n"], ["[1]\n", "cut: invalid range\n"],
  ["[1]\n", "cut: invalid range\n"], ["[1]\n", "cut: invalid range\n"],
], ["cmd:flag:cut:-c", "cmd:flag:cut:-c", "cmd:flag:cut:-c", "cmd:flag:cut:-c", "cmd:flag:cut:-f", "cmd:flag:cut:-c", "cmd:flag:cut:-f", "cmd:flag:cut:-f", "cmd:flag:cut:-f", "cmd:flag:cut:-f"]));

test("l9b1/58-div-cut-bytes-and-input-limit (P-L9b1-13, S-L9b1-1)", async () => {
  await runCaseDirect("58-div-cut-bytes-and-input-limit.case.json", [
    ["6\n"], ["6 o.dat\n"], ["\x00\u00ff\n\u0080\u00c3\n"], ["b\n"], ["1\u26033\n"],
    ["12 12 39 a.txt\n"],
    ["", "bash: wc: aggregate input size limit exceeded (40 bytes)\n", 126],
    ["", "bash: wc: aggregate input size limit exceeded (40 bytes)\n", 126],
    ["pre\n", "bash: cut: aggregate input size limit exceeded (40 bytes)\n", 126],
  ], [
    "cmd:flag:cut:-c", "cmd:flag:wc:-c", "cmd:flag:cut:-c", "cmd:flag:wc:-c", "cmd:flag:cut:-c",
    "cmd:flag:cut:-d", "cmd:flag:cut:-f", "cmd:flag:cut:-d", "cmd:flag:cut:-f", "cmd:flag:cut:-c",
  ]);
});
