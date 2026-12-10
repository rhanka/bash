// L9b S5 parity replay (mkdir rmdir rm touch chmod mktemp) + direct Group D assertions
// (cases 08, 15, 20: P-L9b-10, P-L9b-11, P-L9b-12).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b-s5");
const reportPath = path("../../tmp/parity-report-l9b-s5.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9BS5_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s5/08-rmdir-parents": "P-L9b-10",
    "l9b-s5/15-touch-ref-stamp": "P-L9b-11",
    "l9b-s5/20-chmod-x": "P-L9b-12",
    ...baseExclusions.cases,
  },
};

const { cases, invalid } = loadCases(casesDir);
const outcomes = [];
for (const entry of cases) {
  test(entry.id, async (t) => {
    const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: L9BS5_EXCLUSIONS });
    outcomes.push(o);
    if (o.status === "failed") throw new Error(o.message);
    if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
    else if (o.status === "not-covered") t.skip("not covered");
  });
}
test("l9b-s5 parity report", () => {
  const report = buildReport(outcomes, invalid);
  writeReport(report, reportPath);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.equal(report.cases, 30);
});

async function runCaseDirect(caseFile, expectedSteps, wantFlags) {
  const obj = JSON.parse(readFileSync(path(`../cases/l9b-s5/${caseFile}`), "utf8"));
  const files = {};
  for (const [k, v] of Object.entries(obj.files ?? {})) {
    if (typeof v === "string") files[k] = v;
    else if ("content" in v) {
      const c = v.content;
      files[k] = { content: typeof c === "string" ? c : Buffer.from(c.base64, "base64"), mode: v.mode };
    } else files[k] = Buffer.from(v.base64, "base64");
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
  if (wantFlags) assert.deepEqual(flags, wantFlags, `${obj.id} coverage`);
  return bash;
}

test("l9b-s5/08-rmdir-parents (P-L9b-10)", () => runCaseDirect("08-rmdir-parents.case.json", [
  ["", "", 0],
  ["rmdir: removing directory, 'pa/pb/pc'\nrmdir: removing directory, 'pa/pb'\nrmdir: removing directory, 'pa'\n", "", 0],
  ["", "", 0],
  ["", "", 0],
  ["rc=1\n", "rmdir: failed to remove 'qa': Directory not empty\n", 0],
], ["cmd:flag:mkdir:-p", "cmd:flag:mkdir:-p", "cmd:flag:rmdir:-p"]));

test("l9b-s5/15-touch-ref-stamp (P-L9b-11)", async () => {
  const bash = await runCaseDirect("15-touch-ref-stamp.case.json", [
    ["rc=0\n", "", 0],
    ["rc=1\n", "touch: failed to get attributes of 'missing-ref.txt': No such file or directory\n", 0],
    ["rc=0\n", "", 0],
    ["rc=1\n", "touch: invalid date format 'abc'\n", 0],
  ], ["cmd:flag:touch:-d"]);
  assert.equal((await bash.fs.stat("/home/user/stamped.txt")).mtime.getTime(), -152366400000);
  assert.equal((await bash.fs.stat("/home/user/stamped3.txt")).mtime.getTime(), -152366370000);
  assert.equal(await bash.fs.exists("/home/user/stamped2.txt"), false);
  assert.equal(await bash.fs.exists("/home/user/stamped4.txt"), false);
});

test("l9b-s5/20-chmod-x (P-L9b-12)", async () => {
  const bash = await runCaseDirect("20-chmod-x.case.json", [
    ["", "", 0], ["", "", 0], ["", "", 0], ["", "", 0],
  ], []);
  assert.equal((await bash.fs.stat("/home/user/xfile.txt")).mode, 0o640);
  assert.equal((await bash.fs.stat("/home/user/xdir")).mode, 0o755);
});
