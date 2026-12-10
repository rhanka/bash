// L9b S5 direct tests: stored touch times, mktemp modes/draws/collisions, traversal limit,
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
});

// The kernel generator (shell.rs): xorshift64 seeded at shell creation.
const MASK64 = (1n << 64n) - 1n;
const ALPHA = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_";
function mintedRun(count, skip = 0) {
  let x = 0x9E3779B97F4A7C15n;
  const next = () => {
    x = (x ^ ((x << 13n) & MASK64)) & MASK64;
    x = (x ^ (x >> 7n)) & MASK64;
    x = (x ^ ((x << 17n) & MASK64)) & MASK64;
    return x;
  };
  let out = "";
  for (let i = 0; i < skip + count; i++) {
    const c = ALPHA[Number(next() % 63n)];
    if (i >= skip) out += c;
  }
  return out;
}

test("mktemp draw order, charset, modes and determinism", async () => {
  const bash = new Bash({ cwd: HOME });
  const first = `x.${mintedRun(10)}\n`;
  const r = await bash.exec("mktemp x.XXXXXXXXXX");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [first, "", 0]);
  assert.match(first, /^x\.[A-Za-z0-9_]{10}\n$/);
  assert.equal((await bash.fs.stat(`/home/user/x.${mintedRun(10)}`)).mode, 0o600);
  const again = new Bash({ cwd: HOME }).exec("mktemp x.XXXXXXXXXX");
  assert.equal((await again).stdout, first);
});

test("mktemp collision retry and exhaustion diagnostic", async () => {
  const first = mintedRun(10);
  const second = mintedRun(10, 10);
  const b1 = new Bash({ cwd: HOME, files: { [`/home/user/x.${first}`]: "taken" } });
  const r = await b1.exec("mktemp x.XXXXXXXXXX");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [`x.${second}\n`, "", 0]);
  const b2 = new Bash({
    cwd: HOME,
    executionLimits: { maxLoopIterations: 2 },
    files: { [`/home/user/x.${first}`]: "taken", [`/home/user/x.${second}`]: "taken" },
  });
  const r2 = await b2.exec("mktemp x.XXXXXXXXXX");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode],
    ["", "mktemp: failed to create file via template 'x.XXXXXXXXXX': File exists\n", 1]);
});

test("mktemp directory mode 0700 and missing /tmp failure", async () => {
  const bash = new Bash({ cwd: HOME });
  const r = await bash.exec("mktemp -d -p . d.XXXXXX");
  assert.equal(r.exitCode, 0);
  const st = await bash.fs.stat(`/home/user/${r.stdout.trim()}`);
  assert.equal(st.isDirectory, true);
  assert.equal(st.mode, 0o700);
  const r2 = await bash.exec("mktemp");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode],
    ["", "mktemp: failed to create file via template 'tmp.XXXXXXXXXX': No such file or directory\n", 1]);
});

test("chmod -R traversal entries limit ends the exec at 126", async () => {
  const bash = new Bash({
    cwd: HOME,
    executionLimits: { maxTraversalEntries: 2 },
    files: {
      "/home/user/tree/f1.txt": "x", "/home/user/tree/f2.txt": "x",
      "/home/user/tree/f3.txt": "x", "/home/user/tree/sub/g.txt": "x",
    },
  });
  const r = await bash.exec("chmod -R 600 tree");
  assert.equal(r.stdout, "");
  assert.equal(r.exitCode, 126);
  // The host driver renders the engine limit name into stderr (driver.js limit-exceeded).
  assert.equal(r.stderr, "bash: maxTraversalEntries exceeded\n");
});

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "mktemp"] });
  assert.deepEqual(bash.getCommandNames(), ["mkdir", "mktemp"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
});
