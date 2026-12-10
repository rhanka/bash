// L9b S5 direct tests for the kept slice (mkdir, rm) and the mktemp follow-up
// (l9b-s5e). The rmdir, touch and chmod direct tests moved with their commands
// to follow-up branches (see the patches under tmp/).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const HOME = "/home/user";

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rm"] });
  assert.deepEqual(bash.getCommandNames(), ["mkdir", "rm"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
});

// Independent replica of the kernel generator (shell.rs: fixed seed, xorshift64
// with shifts 13/7/17) and of the section 5.25 alphabet, used to pin the exact
// minted names a fresh shell must print.
const ALPHA = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_";
function makeRng() {
  let x = 0x9E3779B97F4A7C15n;
  const mask = (1n << 64n) - 1n;
  return () => {
    x ^= (x << 13n) & mask;
    x ^= x >> 7n;
    x ^= (x << 17n) & mask;
    x &= mask;
    return x;
  };
}
function mint(rng, n) {
  let s = "";
  for (let i = 0; i < n; i++) s += ALPHA[Number(rng() % 63n)];
  return s;
}

test("mktemp draw order, charset and determinism (S-L9b-3)", async () => {
  const rng = makeRng();
  const first = "foo." + mint(rng, 6);
  const rand = Number(rng() & 0x7fffn);
  const second = "foo." + mint(rng, 6);
  const run = async () => {
    const b = new Bash({ cwd: HOME, files: { "/tmp/seed": "x" } });
    return [await b.exec("mktemp -u foo.XXXXXX"), await b.exec("echo $RANDOM"), await b.exec("mktemp -u foo.XXXXXX")];
  };
  const a = await run();
  const c = await run();
  assert.deepEqual(a.map((r) => [r.stdout, r.stderr, r.exitCode]), [
    [first + "\n", "", 0], [rand + "\n", "", 0], [second + "\n", "", 0],
  ]);
  assert.deepEqual(c.map((r) => r.stdout), a.map((r) => r.stdout));
  assert.match(first.slice(4), /^[A-Za-z0-9_]{6}$/);
  assert.match(second.slice(4), /^[A-Za-z0-9_]{6}$/);
});

test("mktemp modes 0600 file and 0700 directory", async () => {
  const b = new Bash({ cwd: HOME, files: { "/tmp/seed": "x" } });
  const f = (await b.exec("mktemp")).stdout.trim();
  const d = (await b.exec("mktemp -d")).stdout.trim();
  assert.match(f, /^\/tmp\/tmp\.[A-Za-z0-9_]{10}$/);
  assert.match(d, /^\/tmp\/tmp\.[A-Za-z0-9_]{10}$/);
  const fs1 = await b.fs.stat(f);
  assert.equal(fs1.mode, 0o600);
  assert.equal(fs1.isFile, true);
  const ds = await b.fs.stat(d);
  assert.equal(ds.mode, 0o700);
  assert.equal(ds.isDirectory, true);
});

test("mktemp collision retries with fresh draws", async () => {
  const rng = makeRng();
  const first = "foo." + mint(rng, 6);
  const second = "foo." + mint(rng, 6);
  const b = new Bash({ cwd: HOME, files: { [`/home/user/${first}`]: "seed\n" } });
  const r = await b.exec("mktemp foo.XXXXXX");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [second + "\n", "", 0]);
  assert.equal(await b.fs.readFile(`/home/user/${first}`), "seed\n");
  assert.equal(await b.fs.exists(`/home/user/${second}`), true);
});

test("mktemp exhaustion is status 1 with File exists, never 126", async () => {
  const rng = makeRng();
  const first = "foo." + mint(rng, 6);
  const second = "foo." + mint(rng, 6);
  const seeded = () => new Bash({
    cwd: HOME,
    files: { [`/home/user/${first}`]: "a", [`/home/user/${second}`]: "b" },
    executionLimits: { maxLoopIterations: 2 },
  });
  const r = await seeded().exec("mktemp foo.XXXXXX");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "", "mktemp: failed to create file via template 'foo.XXXXXX': File exists\n", 1,
  ]);
  const q = await seeded().exec("mktemp -q foo.XXXXXX");
  assert.deepEqual([q.stdout, q.stderr, q.exitCode], ["", "", 1]);
});

test("mktemp without /tmp fails with the default template quoted", async () => {
  const b = new Bash({ cwd: HOME, files: { "/home/user/a.txt": "hi\n" } });
  const r = await b.exec("mktemp");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "", "mktemp: failed to create file via template 'tmp.XXXXXXXXXX': No such file or directory\n", 1,
  ]);
});

test("restricted shell with mktemp only", async () => {
  const expected = "foo." + mint(makeRng(), 6) + "\n";
  const b = new Bash({ cwd: HOME, commands: ["mktemp"] });
  assert.deepEqual(b.getCommandNames(), ["mktemp"]);
  const r = await b.exec("mktemp -u foo.XXXXXX");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [expected, "", 0]);
});
