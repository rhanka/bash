// L9b S5 parity replay (mkdir rm; rmdir, touch, chmod and mktemp moved to follow-up
// branches by the splits). The rmdir Group D assertion (case 08: P-L9b-10) moved
// with rmdir to tmp/l9b-s5-rmdir.patch. The chmod follow-up (branch
// feat/l9b-s5d-chmod) adds cases 18-23, 24 and 34 plus the chmod Group D assertion
// (case 20: P-L9b-12) proven by the direct test at the end of this file.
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
    ...baseExclusions.cases,
    "l9b-s5/20-chmod-x": "P-L9b-12",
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
  assert.equal(report.cases, 23);
});

// Group D (P-L9b-12, case 20): the reference treats chmod `X` as `x`
// unconditionally; this kernel applies `X` only to a directory or a target
// that already has an execute bit (spec section 5.24). Steps 1-3 agree with
// the snapshot (empty output, status 0, directory modes); step 0 diverges in
// the final fs only: xfile.txt keeps 0640 here where the reference stores
// 0751. The direct assertions below pin every step exactly, plus the final
// fs modes through `fs.stat`.
async function runChmodXDirect() {
  const obj = JSON.parse(readFileSync(path("../cases/l9b-s5/20-chmod-x.case.json"), "utf8"));
  const files = {};
  for (const [k, v] of Object.entries(obj.files ?? {})) {
    files[k] = typeof v === "string" ? v : { content: v.content, mode: v.mode };
  }
  const bash = new Bash({ cwd: obj.cwd ?? "/home/user", files });
  const modes = [];
  const results = [];
  for (const step of obj.steps) {
    results.push(await bash.exec(step.script));
    modes.push((await bash.fs.stat("/home/user/xdir")).mode);
  }
  return { bash, results, modes };
}

test("l9b-s5/20-chmod-x direct (P-L9b-12)", async () => {
  const { bash, results, modes } = await runChmodXDirect();
  assert.deepEqual(results.map((r) => [r.stdout, r.stderr, r.exitCode]), [
    ["", "", 0], ["", "", 0], ["", "", 0], ["", "", 0],
  ]);
  assert.deepEqual(modes, [0o755, 0o755, 0o644, 0o755]);
  assert.equal((await bash.fs.stat("/home/user/xfile.txt")).mode, 0o640);
  assert.equal((await bash.fs.stat("/home/user/xdir")).mode, 0o755);
});

test("l9b-s5/20-chmod-x negative control (empty whitelist fails)", async () => {
  const entry = cases.find((c) => c.id === "l9b-s5/20-chmod-x");
  assert.ok(entry, "case 20 loaded");
  const o = await evaluateCase({
    adapter: sentropic, entry, snapshotsDir: casesDir,
    exclusions: { divergences: {}, cases: {} },
  });
  assert.equal(o.status, "failed");
  assert.deepEqual(o.paths, ['fs["/home/user/xfile.txt"]']);
  assert.match(o.message, /fs\["\/home\/user\/xfile\.txt"\]/);
});
