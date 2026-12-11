// L9b S5 oracle replay and exact assertions for decided divergences.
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
    "l9b-s5/15-touch-ref-stamp": "P-L9b-11+P-L9b-16",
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
  assert.equal(report.cases, 38);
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

test("l9b-s5/15-touch-ref-stamp (P-L9b-11, P-L9b-16)", async () => {
  const bash = await runCaseDirect("15-touch-ref-stamp.case.json", [
    ["rc=0\n", "", 0],
    ["rc=1\n", "touch: failed to get attributes of 'missing-ref.txt': No such file or directory\n", 0],
    ["rc=0\n", "", 0],
    ["rc=1\n", "touch: invalid date format 'abc'\n", 0],
    ["rc=1\n", "touch: invalid date format 'Wed, 01 Jan 2025 00:00:00 GMT'\n", 0],
  ], ["cmd:flag:touch:-d", "cmd:flag:touch:-d"]);
  assert.equal((await bash.fs.stat("/home/user/stamped.txt")).mtime.getTime(), -152366400000);
  assert.equal((await bash.fs.stat("/home/user/stamped3.txt")).mtime.getTime(), -152366370000);
  assert.equal(await bash.fs.readFile("/home/user/a.txt"), "hello\n");
  assert.equal(await bash.fs.readFile("/home/user/ref.txt"), "");
  const home = bash.fs.getAllPaths().filter((p) => p.startsWith("/home/user")).sort();
  assert.deepEqual(home, [
    "/home/user", "/home/user/a.txt", "/home/user/d", "/home/user/d/f.txt",
    "/home/user/d/sub", "/home/user/d/sub/g.txt", "/home/user/ref.txt",
    "/home/user/stamped.txt", "/home/user/stamped3.txt",
  ]);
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
