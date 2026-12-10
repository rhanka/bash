// L9b S6 parity replay (cp, readlink, stat) + direct Group D assertions (P-L9b-13). The P-L9b-17 merge
// steps ride in case 05 and replay strict; directory modes are asserted in the direct tests. Cases
// 16/17/18/22 build `ln -s` fixtures (sibling slice S6b, not on this base): pending on the local key
// below (section 2.4 item 6 pattern) and proved exactly in test/l9b-s6-direct.test.mjs.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b-s6");
const reportPath = path("../../tmp/parity-report-l9b-s6.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9BS6_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s6/06-cp-checks": "P-L9b-13",
    "l9b-s6/07-cp-verbose-scan": "P-L9b-13",
    "l9b-s6/16-readlink-plain": "pending-ln-fixtures-s6b",
    "l9b-s6/17-readlink-canon": "pending-ln-fixtures-s6b",
    "l9b-s6/18-readlink-loops": "pending-ln-fixtures-s6b",
    "l9b-s6/22-stat-links": "pending-ln-fixtures-s6b",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9BS6_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l9b-s6 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

async function runCaseDirect(caseFile, expectedSteps) {
  const obj = JSON.parse(readFileSync(path(`../cases/l9b-s6/${caseFile}`), "utf8"));
  const files = {};
  for (const [k, v] of Object.entries(obj.files ?? {})) {
    if (typeof v === "string") files[k] = v;
    else if ("content" in v) files[k] = { ...v, content: typeof v.content === "string" ? v.content : Buffer.from(v.content.base64, "base64") };
    else files[k] = Buffer.from(v.base64, "base64");
  }
  const bash = new Bash({ executionLimitProfile: "normal", cwd: obj.cwd ?? "/home/user", files });
  for (let i = 0; i < obj.steps.length; i++) {
    const step = obj.steps[i];
    const r = await bash.exec(step.script, step.stdin !== undefined ? { stdin: step.stdin } : {});
    const [out, err = "", code = 0] = expectedSteps[i];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${obj.id} step ${i}: ${step.script}`);
  }
}

test("l9b-s6/06-cp-checks (Group D P-L9b-13: constructed destinations)", () => runCaseDirect("06-cp-checks.case.json", [
  ["", "cp: 'a.txt' and 'a.txt' are the same file\n", 1],
  ["", "cp: cannot copy a directory, 'd', into itself, 'd/sub/d'\n", 1],
  ["beta\n"],
  ["alpha\n"],
  ["alpha\n"],
]));

test("l9b-s6/07-cp-verbose-scan (Group D P-L9b-13: verbose quoting)", () => runCaseDirect("07-cp-verbose-scan.case.json", [
  ["'a.txt' -> 'v1.txt'\n"],
  ["'a.txt' -> 'd/a.txt'\n"],
  ["'a.txt' -> 'v2.txt'\n"],
  ["", "cp: invalid option -- 'a'\n", 1],
  ["", "cp: invalid option -- 'f'\n", 1],
  ["", "cp: unrecognized option '--bogus'\n", 1],
  ["", "cp: missing destination file operand\n", 1],
  ["", "cp: missing destination file operand\n", 1],
  ["alpha\n"],
]));

