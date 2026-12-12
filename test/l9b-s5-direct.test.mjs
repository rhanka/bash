// Direct tests for the L9b S5 filesystem commands.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";
import { INTERNAL } from "./kt.mjs";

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
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rmdir", "rm", "touch", "chmod"] });
  assert.deepEqual(bash.getCommandNames(), ["chmod", "mkdir", "rm", "rmdir", "touch"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
  const touched = await bash.exec("touch touched.txt");
  assert.equal(touched.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/touched.txt"), true);
  const gone = await bash.exec("rmdir made");
  assert.equal(gone.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), false);
});

test("chmod octal and symbolic modes through fs.stat", async () => {
  const bash = new Bash({
    cwd: HOME,
    files: { "/home/user/f.txt": { content: "x\n", mode: 0o644 }, "/home/user/d/g.txt": "y\n" },
  });
  assert.equal((await bash.exec("chmod 600 f.txt")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o600);
  assert.equal((await bash.exec("chmod u+x f.txt")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o700);
  assert.equal((await bash.exec("chmod -R 640 d")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/d")).mode, 0o640);
  assert.equal((await bash.fs.stat("/home/user/d/g.txt")).mode, 0o640);
  const bad = await bash.exec("chmod 999 f.txt");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["", "chmod: invalid mode: '999'\n", 1]);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o700);
});

// Section 5.32 row 12 (review B1): `chmod -R` walks the tree at the depth
// limit and again past it before mutating; a deeper tree fails with 126 on
// maxTraversalDepth and changes nothing, an over-wide tree fails on
// maxTraversalEntries first (entries are judged before depth), and one work
// unit per base-walk entry is charged after the walks, before the root chmod.
function probed(executionLimits, files) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const orig = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const r = orig.apply(this, args);
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
      }
    },
  };
  return { bash: new Bash({ cwd: HOME, files, executionLimits, [INTERNAL]: hooks }), last };
}

const TREE_NODES = ["/home/user/tree", "/home/user/tree/f.txt", "/home/user/tree/sub", "/home/user/tree/sub/g.txt", "/home/user/tree/sub/deep", "/home/user/tree/sub/deep/h.txt"];
const treeFiles = () => ({
  "/home/user/tree/f.txt": { content: "x\n", mode: 0o644 },
  "/home/user/tree/sub/g.txt": { content: "x\n", mode: 0o644 },
  "/home/user/tree/sub/deep/h.txt": { content: "x\n", mode: 0o644 },
});
async function treeModes(bash) {
  const out = [];
  for (const n of TREE_NODES) out.push((await bash.fs.stat(n)).mode);
  return out;
}
const TREE_BEFORE = [0o755, 0o644, 0o755, 0o644, 0o755, 0o644];

test("chmod -R depth limit fails 126 with no mutation (one small limit at a time)", async () => {
  for (const [limits, script, wantLimit] of [
    [{ maxTraversalDepth: 1 }, "chmod -R 600 tree", "maxTraversalDepth"],
    [{ maxTraversalDepth: 2 }, "chmod -R 600 tree", "maxTraversalDepth"],
    [{ maxTraversalDepth: 1 }, "chmod -R -v 600 tree", "maxTraversalDepth"],
    [{ maxTraversalDepth: 1 }, "chmod -R u+x tree", "maxTraversalDepth"],
  ]) {
    const { bash, last } = probed(limits, treeFiles());
    assert.deepEqual(await treeModes(bash), TREE_BEFORE, script);
    const r = await bash.exec(script);
    assert.deepEqual([r.exitCode, last.limit, r.stdout, r.stderr], [126, wantLimit, "", `bash: ${wantLimit} exceeded\n`], script);
    assert.deepEqual(await treeModes(bash), TREE_BEFORE, `${script} mutated nothing`);
  }
  const ok = probed({ maxTraversalDepth: 3 }, treeFiles());
  assert.equal((await ok.bash.exec("chmod -R 600 tree")).exitCode, 0);
  assert.deepEqual(await treeModes(ok.bash), [0o600, 0o600, 0o600, 0o600, 0o600, 0o600]);
});

test("chmod -R entries limit fails 126 before depth, with no mutation", async () => {
  for (const [limits, wantLimit] of [
    [{ maxTraversalEntries: 1 }, "maxTraversalEntries"],
    [{ maxTraversalEntries: 4 }, "maxTraversalEntries"],
    [{ maxTraversalDepth: 1, maxTraversalEntries: 1 }, "maxTraversalEntries"],
  ]) {
    const { bash, last } = probed(limits, treeFiles());
    const r = await bash.exec("chmod -R 600 tree");
    assert.deepEqual([r.exitCode, last.limit, r.stdout, r.stderr], [126, wantLimit, "", `bash: ${wantLimit} exceeded\n`], JSON.stringify(limits));
    assert.deepEqual(await treeModes(bash), TREE_BEFORE, `${JSON.stringify(limits)} mutated nothing`);
  }
  const ok = probed({ maxTraversalEntries: 5 }, treeFiles());
  assert.equal((await ok.bash.exec("chmod -R 600 tree")).exitCode, 0);
  assert.deepEqual(await treeModes(ok.bash), [0o600, 0o600, 0o600, 0o600, 0o600, 0o600]);
});

test("chmod -R charges one work unit per base entry before any mutation", async () => {
  const wide = {};
  for (let i = 0; i < 40; i++) wide[`/home/user/w/f${String(i).padStart(2, "0")}.txt`] = { content: "x\n", mode: 0o644 };
  const budgeted = probed({ maxWorkUnits: 50 }, wide);
  const r = await budgeted.bash.exec("chmod -R 600 w");
  assert.deepEqual([r.exitCode, budgeted.last.limit, r.stdout], [126, "maxWorkUnits", ""]);
  assert.equal((await budgeted.bash.fs.stat("/home/user/w")).mode, 0o755);
  for (let i = 0; i < 40; i++) {
    assert.equal((await budgeted.bash.fs.stat(`/home/user/w/f${String(i).padStart(2, "0")}.txt`)).mode, 0o644, `f${i} unchanged`);
  }
  const ok = probed({ maxWorkUnits: 120 }, wide);
  assert.equal((await ok.bash.exec("chmod -R 600 w")).exitCode, 0);
  assert.equal((await ok.bash.fs.stat("/home/user/w")).mode, 0o600);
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
