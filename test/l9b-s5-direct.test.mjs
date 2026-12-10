// L9b S5 direct tests for the kept slice plus the touch follow-up (mkdir, rm, touch):
// stored touch times, -a/-m selectivity, errata field bounds, dangling-link creation,
// restricted registry (spec section 7 gate 3 sandbox subjects for this slice).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const HOME = "/home/user";
const mt = async (bash, p) => (await bash.fs.stat(p)).mtime.getTime();

test("touch stored times: -d string, @epoch, -t stamp, -r reference", async () => {
  const bash = new Bash({ cwd: HOME, files: { "/home/user/a.txt": "x\n" } });
  let r = await bash.exec("touch -d '1965-03-04 12:00:00' a.txt");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.equal(await mt(bash, "/home/user/a.txt"), Date.UTC(1965, 2, 4, 12, 0, 0));
  r = await bash.exec("touch -d @0 b.txt");
  assert.equal(r.exitCode, 0);
  assert.equal(await mt(bash, "/home/user/b.txt"), 0);
  r = await bash.exec("touch -t 196503041200.30 c.txt");
  assert.equal(r.exitCode, 0);
  assert.equal(await mt(bash, "/home/user/c.txt"), Date.UTC(1965, 2, 4, 12, 0, 30));
  await bash.exec("touch -d @86400 ref.txt");
  r = await bash.exec("touch -r ref.txt out.txt");
  assert.equal(r.exitCode, 0);
  assert.equal(await mt(bash, "/home/user/out.txt"), 86400000);
});

test("touch -a/-m selectivity, -r missing and -t garbage create nothing", async () => {
  const bash = new Bash({ cwd: HOME, files: { "/home/user/a.txt": "x\n" } });
  await bash.exec("touch -d @86400 a.txt");
  assert.equal(await mt(bash, "/home/user/a.txt"), 86400000);
  await bash.exec("touch -a -d @0 a.txt");
  assert.equal(await mt(bash, "/home/user/a.txt"), 86400000);
  await bash.exec("touch -m -d @0 a.txt");
  assert.equal(await mt(bash, "/home/user/a.txt"), 0);
  const r1 = await bash.exec("touch -r nope.txt out.txt");
  assert.deepEqual([r1.stdout, r1.stderr, r1.exitCode],
    ["", "touch: failed to get attributes of 'nope.txt': No such file or directory\n", 1]);
  assert.equal(await bash.fs.exists("/home/user/out.txt"), false);
  const r2 = await bash.exec("touch -t abc out2.txt");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["", "touch: invalid date format 'abc'\n", 1]);
  assert.equal(await bash.fs.exists("/home/user/out2.txt"), false);
  const r3 = await bash.exec("touch -t 202401021200.5 out3.txt");
  assert.deepEqual([r3.stdout, r3.stderr, r3.exitCode],
    ["", "touch: invalid date format '202401021200.5'\n", 1]);
  assert.equal(await bash.fs.exists("/home/user/out3.txt"), false);
  for (const [script, letter] of [["touch -t", "t"], ["touch -r", "r"], ["touch --date", "d"]]) {
    const rm = await bash.exec(script);
    assert.deepEqual([rm.stdout, rm.stderr, rm.exitCode],
      ["", `touch: option requires an argument -- '${letter}'\n`, 1], script);
  }
});

test("touch -d errata bounds: 24:00 rolls, day 32 and second 60 rejected", async () => {
  const bash = new Bash({ cwd: HOME });
  const ok = await bash.exec("touch -d '2024-01-02 24:00' h24.txt");
  assert.deepEqual([ok.stdout, ok.stderr, ok.exitCode], ["", "", 0]);
  assert.equal(await mt(bash, "/home/user/h24.txt"), Date.UTC(2024, 0, 3));
  for (const bad of ["2024-01-32", "2024-01-02 24:01", "2024-01-02 23:59:60"]) {
    const r = await bash.exec(`touch -d '${bad}' bad.txt; echo rc=$?`);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode],
      ["rc=1\n", `touch: invalid date format '${bad}'\n`, 0], bad);
    assert.equal(await bash.fs.exists("/home/user/bad.txt"), false, bad);
  }
});

test("touch on a dangling link creates and stamps its target", async () => {
  const bash = new Bash({ cwd: HOME });
  await bash.fs.symlink("/home/user/target.txt", "/home/user/dangle");
  const r = await bash.exec("touch -d @86400 dangle");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  assert.equal((await bash.fs.lstat("/home/user/dangle")).isSymbolicLink, true);
  assert.equal(await bash.fs.readFile("/home/user/target.txt"), "");
  assert.equal(await mt(bash, "/home/user/target.txt"), 86400000);
});

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rm", "touch"] });
  assert.deepEqual(bash.getCommandNames(), ["mkdir", "rm", "touch"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
  const t = await bash.exec("touch made/f.txt");
  assert.equal(t.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made/f.txt"), true);
});
