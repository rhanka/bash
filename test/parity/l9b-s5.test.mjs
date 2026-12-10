// L9b S5 parity replay (mkdir rmdir rm; touch, chmod and mktemp moved to follow-up
// branches by the splits) + direct Group D assertion (case 08: P-L9b-10).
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
  assert.equal(report.cases, 20);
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

// Group D proof (spec sections 2.4 item 5 and 7 gate 2): divergent step
// index 4 only. Steps 0-3 assert snapshot equality; step 4 asserts the
// section 5.21 values; the final fs state is asserted after the steps.
test("l9b-s5/08-rmdir-parents (P-L9b-10)", async () => {
  const expected = [
    ["", "", 0],
    ["rmdir: removing directory, 'pa/pb/pc'\nrmdir: removing directory, 'pa/pb'\nrmdir: removing directory, 'pa'\n", "", 0],
    ["", "", 0],
    ["", "", 0],
    ["rc=1\n", "rmdir: failed to remove 'qa': Directory not empty\n", 0],
  ];
  const bash = await runCaseDirect("08-rmdir-parents.case.json", expected,
    ["cmd:flag:mkdir:-p", "cmd:flag:mkdir:-p", "cmd:flag:rmdir:-p"]);
  const snap = JSON.parse(readFileSync(path("../cases/l9b-s5/08-rmdir-parents.snap.json"), "utf8"));
  for (let i = 0; i < 4; i++) {
    assert.deepEqual(expected[i], [snap.steps[i].stdout, snap.steps[i].stderr, snap.steps[i].exitCode],
      `l9b-s5/08-rmdir-parents step ${i} snapshot equality`);
  }
  for (const p of ["pa", "pa/pb", "pa/pb/pc", "qa/qb"]) {
    assert.equal(await bash.fs.exists(`/home/user/${p}`), false, `l9b-s5/08-rmdir-parents: ${p} gone`);
  }
  assert.equal((await bash.fs.lstat("/home/user/qa")).isDirectory, true, "l9b-s5/08-rmdir-parents: qa remains a directory");
  assert.equal((await bash.fs.lstat("/home/user/qa/keep.txt")).isFile, true, "l9b-s5/08-rmdir-parents: qa/keep.txt remains a file");
  assert.deepEqual(Buffer.from(await bash.fs.readFileBuffer("/home/user/qa/keep.txt")), Buffer.alloc(0), "l9b-s5/08-rmdir-parents: qa/keep.txt content");
});
