// L6b-1 slice S2 parity replay (let, getopts) + direct Group D assertions
// (V48-V50), V51/V52 partial-case assertions, the pending-l6b2 shift step,
// and the getopts string-length cap.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l6b1");
const reportPath = path("../../tmp/parity-report-l6b1-s2.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const S2_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: { ...baseExclusions.cases },
};

function caseAndSnap(name) {
  const caseObj = JSON.parse(readFileSync(path(`../cases/l6b1/${name}.case.json`), "utf8"));
  const snapObj = JSON.parse(readFileSync(path(`../cases/l6b1/${name}.snap.json`), "utf8"));
  return [caseObj, snapObj];
}

async function runCaseSteps(name) {
  const [caseObj, snapObj] = caseAndSnap(name);
  const bash = new Bash({ executionLimitProfile: "normal", cwd: caseObj.cwd });
  const results = [];
  for (const step of caseObj.steps) results.push(await bash.exec(step.script));
  return { bash, caseObj, snapObj, results };
}

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const outcomes = [];
  for (const entry of cases) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: sentropic, entry, snapshotsDir: casesDir, exclusions: S2_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l6b1-s2 parity report", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

test("l6b1/div-let-readonly (V48): let readonly assignment is the fatal readonly path", async () => {
  const { results } = await runCaseSteps("div-let-readonly");
  assert.deepEqual([results[0].stdout, results[0].stderr, results[0].exitCode], ["out:1:5\n", "bash: R: readonly variable\n", 0]);
  assert.equal(results[0].env.R, "5");
});

test("l6b1/div-let-divzero (V49): compound /= and %= by zero are diagnosed, target unchanged", async () => {
  const { results } = await runCaseSteps("div-let-divzero");
  assert.deepEqual(
    [results[0].stdout, results[0].stderr, results[0].exitCode],
    ["1:1:7\n2:1:7\n", "bash: let: x/=0: division by 0\nbash: let: x%=0: division by 0\n", 0],
  );
});

test("l6b1/div-getopts-opterr (V50): OPTERR=0 suppresses verbose diagnostics", async () => {
  const { results } = await runCaseSteps("div-getopts-opterr");
  assert.deepEqual([results[0].stdout, results[0].stderr, results[0].exitCode], ["1:0:?:\n2:0:?:\n", "", 0]);
});

test("l6b1/let-state (V51): nameref assignment removes the binding; all other steps match the snapshot", async () => {
  const { snapObj, results } = await runCaseSteps("let-state");
  const want = snapObj.steps[0].stdout.replace("n1:1:9:0\nn2:5:9\n", "n1:1:unset:0\nn2:5:unset\n");
  assert.deepEqual([results[0].stdout, results[0].stderr, results[0].exitCode], [want, snapObj.steps[0].stderr, snapObj.steps[0].exitCode]);
  assert.equal(results[0].env.tgt, snapObj.steps[0].env.tgt);
  assert.equal(results[0].env.ref, snapObj.steps[0].env.ref);
});

test("l6b1/getopts-badname (V52): $arr prefers the array element; every other line matches the snapshot", async () => {
  const { snapObj, results } = await runCaseSteps("getopts-badname");
  const want = snapObj.steps[0].stdout.replace("ar:0:a:x:y:2\n", "ar:0:x:x:y:2\n");
  assert.deepEqual([results[0].stdout, results[0].stderr, results[0].exitCode], [want, snapObj.steps[0].stderr, snapObj.steps[0].exitCode]);
  assert.equal(results[0].env.arr, snapObj.steps[0].env.arr);
});

test("l6b1/let-quote-adjacency (V53): a closed quote after an operand is a syntax error here", async () => {
  const { results } = await runCaseSteps("let-quote-adjacency");
  assert.deepEqual(
    [results[0].stdout, results[0].stderr, results[0].exitCode],
    [
      "1::1\n2::1\n3:1\n4::1\n5:1\n6:1\n",
      "bash: let: a \"x\": \"x\": syntax error: invalid arithmetic operator (error token is \"\"x\"\")\n" +
        "bash: let: b=7 \"x\": \"x\": syntax error: invalid arithmetic operator (error token is \"\"x\"\")\n" +
        "bash: let: \"x\" 1: 1: syntax error: invalid arithmetic operator (error token is \"1\")\n" +
        "bash: let: a \"x\" 1: \"x\" 1: syntax error: invalid arithmetic operator (error token is \"\"x\" 1\")\n" +
        "bash: let: a 'x': 'x': syntax error: invalid arithmetic operator (error token is \"'x'\")\n" +
        "bash: let: a \"x\" + 1: \"x\" + 1: syntax error: invalid arithmetic operator (error token is \"\"x\" + 1\")\n",
      0,
    ],
  );
  assert.equal(results[0].env.b, undefined);
  assert.equal(results[0].env.c, undefined);
});

test("l6b1/getopts-basic-loop (pending-l6b2): loop step matches; shift finisher is still 127", async () => {
  const { snapObj, results } = await runCaseSteps("getopts-basic-loop");
  assert.deepEqual(
    [results[0].stdout, results[0].stderr, results[0].exitCode],
    [snapObj.steps[0].stdout, snapObj.steps[0].stderr, snapObj.steps[0].exitCode],
  );
  assert.deepEqual(
    [results[1].stdout, results[1].stderr, results[1].exitCode],
    ["rem:127:-a -b val -c rest\n", "bash: shift: command not found\n", 0],
  );
});

test("l6b1-s2 caps: getopts separate argument is charged to maxWorkUnits before any state write", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } });
  const r = await bash.exec('getopts "b:" o; echo "rc:$?:$o:${#OPTARG}:$OPTIND"', { args: ["-b", "x".repeat(16384)] });
  assert.equal(r.exitCode, 126);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: execution: aggregate work limit exceeded (50)\n");
  assert.equal(r.env.o, undefined);
  assert.equal(r.env.OPTARG, undefined);
  assert.equal(r.env.__GETOPTS_CHARINDEX, undefined);
  assert.equal(r.env.OPTIND, "1");
  const after = await bash.exec("echo ok");
  assert.deepEqual([after.stdout, after.stderr, after.exitCode], ["ok\n", "", 0]);
});

test("l6b1-s2 caps: getopts candidate over maxStringLength writes no state and the instance stays usable", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits: { maxStringLength: 4 } });
  const r = await bash.exec('getopts "b:" o; echo "rc:$?:$o:$OPTARG:$OPTIND"', { args: ["-b", "longvalue"] });
  assert.equal(r.exitCode, 126);
  assert.equal(r.stderr, "bash: maxStringLength exceeded\n");
  assert.equal(r.env.o, undefined);
  assert.equal(r.env.OPTARG, undefined);
  assert.equal(r.env.__GETOPTS_CHARINDEX, undefined);
  assert.equal(r.env.OPTIND, "1");
  const after = await bash.exec("echo ok");
  assert.deepEqual([after.stdout, after.stderr, after.exitCode], ["ok\n", "", 0]);
});
