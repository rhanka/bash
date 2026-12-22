// L9a-1 slice S2 parity replay for grep context options (-A, -B, -C), quoted file-pattern
// globs and recursive walk limits, and direct P-L9a1-7 assertion.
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
const reportPath = path("../../tmp/parity-report-l9a1-s2.json");
const CONTEXT_IDS = new Set([
  "l9a1/s2-01-grep-flag-upper-a",
  "l9a1/s2-02-grep-flag-upper-b",
  "l9a1/s2-03-grep-flag-upper-c",
  "l9a1/s2-04-grep-context-forms",
  "l9a1/s2-05-grep-context-modes",
  "l9a1/s2-19-div-grep-context-selected",
]);
const GLOB_IDS = new Set([
  "l9a1/s2-13-grep-file-pattern-dir",
  "l9a1/s2-14-grep-file-pattern-none",
  "l9a1/s2-15-grep-file-pattern-globstar",
  "l9a1/s2-16-grep-file-pattern-recursive",
  "l9a1/s2-17-grep-limit-walk-operations",
  "l9a1/s2-18-grep-limit-walk-files",
  "l9a1/s2-20-div-grep-glob-syntax",
]);

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9A1_S2_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9a1/s2-19-div-grep-context-selected": "P-L9a1-7",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => CONTEXT_IDS.has(c.id) || GLOB_IDS.has(c.id));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({
        adapter: sentropic,
        entry,
        snapshotsDir: casesDir,
        exclusions: L9A1_S2_EXCLUSIONS,
      });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9a1 parity report (s2)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

test("l9a1/s2-19-div-grep-context-selected (P-L9a1-7): selected line in trailing context", async () => {
  const caseObj = JSON.parse(readFileSync(path("../cases/l9a1/s2-19-div-grep-context-selected.case.json"), "utf8"));
  const bash = new Bash({ executionLimitProfile: "normal", cwd: caseObj.cwd, files: caseObj.files });
  const expected = [
    "1:1 foo\n2-2 x\n--\n4:4 foo\n5:5 foo\n6-6 x\n",
    "adj.txt:1 foo\nadj.txt-2 x\n--\nadj.txt:4 foo\nadj.txt:5 foo\nadj.txt-6 x\ne.txt:b2 foo\ne.txt-b3 x\n",
    "foo\n2 x\n--\nfoo\nfoo\n6 x\n",
    "1:1 foo\n2-2 x\n3-3 x\n4:4 foo\n5:5 foo\n6-6 x\n",
  ];
  for (let i = 0; i < caseObj.steps.length; i++) {
    const r = await bash.exec(caseObj.steps[i].script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [expected[i], "", 0], caseObj.steps[i].script);
  }
});
