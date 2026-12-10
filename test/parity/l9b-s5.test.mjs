// L9b S5 parity replay (mkdir rm, plus mktemp restored by the l9b-s5e follow-up;
// rmdir, touch and chmod moved to follow-up branches by the splits). The rmdir
// Group D assertion (case 08: P-L9b-10) moved with rmdir to tmp/l9b-s5-rmdir.patch.
// Cases 24-28 are strict shape cases (no local key). The S-L9b-3 sandbox row
// (deterministic minted names) cannot be a snapshot case: the recorder reports
// a full-name case `unstable` because the reference mints host-random names, so
// it is proved below by runCaseDirect-style exact assertions plus final fs.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l9b-s5");
const reportPath = path("../../tmp/parity-report-l9b-s5.json");

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9BS5_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: { ...baseExclusions.cases },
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

// runCaseDirect-style runner (modelled on test/parity/l9b1.test.mjs): exact
// per-step [stdout, stderr, exitCode] on one fresh shell, then final fs checks
// by the caller on the returned shell.
async function runStepsDirect(steps, expectedSteps, files) {
  const flags = [];
  const bash = new Bash({
    cwd: "/home/user",
    files,
    coverage: { hit: (f) => { if (f.startsWith("cmd:flag:")) flags.push(f); } },
  });
  for (let i = 0; i < steps.length; i++) {
    const r = await bash.exec(steps[i]);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], expectedSteps[i], `step ${i}: ${steps[i]}`);
  }
  return { bash, flags };
}

test("l9b-s5 mktemp deterministic names (Group D S-L9b-3)", async () => {
  const { bash, flags } = await runStepsDirect([
    "mktemp -u foo.XXXXXX",
    "echo $RANDOM",
    "mktemp -u foo.XXXXXX",
    "mktemp",
    "mktemp -d bar.XXXXXX",
    "(x=$(mktemp -u sub.XXXXXX); echo $x)",
  ], [
    ["foo.MSqDXn\n", "", 0],
    ["29391\n", "", 0],
    ["foo.VrxE7H\n", "", 0],
    ["/tmp/tmp.BOT3jfXVu6\n", "", 0],
    ["bar.tkcIoI\n", "", 0],
    ["sub.idaXFy\n", "", 0],
  ], { "/home/user/a.txt": "hello\n", "/tmp/seed": "x" });
  assert.deepEqual(flags, ["cmd:flag:mktemp:-u", "cmd:flag:mktemp:-u", "cmd:flag:mktemp:-d", "cmd:flag:mktemp:-u"]);
  const file = await bash.fs.stat("/tmp/tmp.BOT3jfXVu6");
  assert.equal(file.mode, 0o600);
  assert.equal(file.isFile, true);
  const dir = await bash.fs.stat("/home/user/bar.tkcIoI");
  assert.equal(dir.mode, 0o700);
  assert.equal(dir.isDirectory, true);
  for (const dry of ["/home/user/foo.MSqDXn", "/home/user/foo.VrxE7H", "/home/user/sub.idaXFy"]) {
    assert.equal(await bash.fs.exists(dry), false, dry);
  }
  assert.equal(await bash.fs.readFile("/home/user/a.txt"), "hello\n");
});
