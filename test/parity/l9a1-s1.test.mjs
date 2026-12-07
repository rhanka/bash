// L9a-1 slice S1 parity replay + direct Group D divergence assertions (P-L9a1-1, P-L9a1-2, P-L9a1-10) and V22.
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
const reportPath = path("../../tmp/parity-report-l9a1-s1.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9A1_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9a1/s1-35-grep-stream-order": "V22",
    "l9a1/s1-41-grep-unicode": "P-L9a1-10: step 3 (grep -w 'né')",
    "l9a1/s1-52-div-grep-only-matching-empty": "P-L9a1-1",
    "l9a1/s1-53-div-grep-word-regexp": "P-L9a1-10",
    "l9a1/s1-54-div-grep-bytes": "P-L9a1-2",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => c.name.startsWith("s1-"));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9A1_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9a1 parity report (s1)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

test("l9a1/s1-35-grep-stream-order (V22): stdout before stderr without materializing /dev/null", async () => {
  const caseObj = JSON.parse(readFileSync(path("../cases/l9a1/s1-35-grep-stream-order.case.json"), "utf8"));
  const snapObj = JSON.parse(readFileSync(path("../cases/l9a1/s1-35-grep-stream-order.snap.json"), "utf8"));
  const bash = new Bash({ executionLimitProfile: "normal", cwd: caseObj.cwd, files: caseObj.files });
  for (let i = 0; i < caseObj.steps.length; i++) {
    const r = await bash.exec(caseObj.steps[i].script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [snapObj.steps[i].stdout, snapObj.steps[i].stderr, snapObj.steps[i].exitCode]);
  }
  assert.equal(await bash.fs.readFile("/dev/null"), "");
});

test("l9a1/s1-41-grep-unicode (P-L9a1-10 step 3): UTF-8 parity plus GNU -w on 'né'", async () => {
  const caseObj = JSON.parse(readFileSync(path("../cases/l9a1/s1-41-grep-unicode.case.json"), "utf8"));
  const snapObj = JSON.parse(readFileSync(path("../cases/l9a1/s1-41-grep-unicode.snap.json"), "utf8"));
  const bash = new Bash({ executionLimitProfile: "normal", cwd: caseObj.cwd });
  for (let i = 0; i < caseObj.steps.length; i++) {
    const { script, stdin } = caseObj.steps[i];
    const r = await bash.exec(script, { stdin });
    if (i === 3) {
      assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["été né\n", "", 0]);
    } else {
      assert.deepEqual([r.stdout, r.stderr, r.exitCode], [snapObj.steps[i].stdout, snapObj.steps[i].stderr, snapObj.steps[i].exitCode]);
    }
  }
});

test("l9a1/s1-52-div-grep-only-matching-empty (P-L9a1-1): empty -o parts are not printed", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w", files: { "/w/ob.txt": "abbc\nxyz\n" } });
  const stdin = "abbc\nxyz\n";
  for (const [script, out] of [
    ["grep -o 'b*'", "bb\n"],
    ["grep -o 'x*'; echo $?", "x\n0\n"],
    ["grep -on 'q*'; echo $?", "0\n"],
    ["grep -o 'b*' ob.txt; echo $?", "bb\n0\n"],
  ]) {
    const r = await bash.exec(script, { stdin });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, "", 0], script);
  }
});

test("l9a1/s1-53-div-grep-word-regexp (P-L9a1-10): GNU -w boundary checks", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w" });
  const stdin = "x-y\n -y\n-y z\nab\n\n";
  for (const [script, out] of [
    ["grep -n -w -- -y", "2: -y\n3:-y z\n"],
    ["grep -n -w ''", "2: -y\n3:-y z\n5:\n"],
    ["grep -c -w -F -- -y", "2\n"],
    ["printf 'ab-\\nb- c\\n' | grep -n -w 'b.'", "2:b- c\n"],
  ]) {
    const r = await bash.exec(script, { stdin });
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, "", 0], script);
  }
});

test("l9a1/s1-54-div-grep-bytes (P-L9a1-2): non-UTF-8 bytes preserved unchanged", async () => {
  const bin = Buffer.from([0xff, 0x61, 0x0a, 0xfe, 0x62, 0x0a]);
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/w", files: { "/w/bin.txt": bin } });
  let r = await bash.exec("grep a bin.txt > g.out; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["0\n", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/g.out")), Buffer.from([0xff, 0x61, 0x0a]));

  r = await bash.exec("grep -o a bin.txt > o.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/o.out")), Buffer.from([0x61, 0x0a]));

  r = await bash.exec("grep -c . bin.txt");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["2\n", "", 0]);

  r = await bash.exec("grep -v a bin.txt > v.out");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/w/v.out")), Buffer.from([0xfe, 0x62, 0x0a]));
});
