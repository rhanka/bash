// L9b S6 direct tests: stat Modify line, snapshot-pinned texts, and the readlink -f limit (section 5.32 row 11).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL } from "./kt.mjs";

const FILES = {
  "/home/user/a.txt": "alpha\n",
  "/home/user/b.txt": "beta\n",
  "/home/user/d/f.txt": "eff\n",
  "/home/user/d/sub/g.txt": "gee\n",
  "/home/user/modefile": { content: "M\n", mode: 384 },
};

function probed(executionLimits) {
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
  return { bash: new Bash({ executionLimitProfile: "normal", executionLimits, cwd: "/home/user", files: FILES, [INTERNAL]: hooks }), last };
}

test("stat default block Modify line renders the stored millisecond time in UTC", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const cases = [
    [0, "1970-01-01T00:00:00.000Z"],
    [Date.UTC(1965, 2, 4, 12, 0, 0, 123), "1965-03-04T12:00:00.123Z"],
    [-1, "1969-12-31T23:59:59.999Z"],
  ];
  for (const [ms, want] of cases) {
    await bash.fs.utimes("/home/user/a.txt", new Date(ms), new Date(ms));
    const r = await bash.exec("stat a.txt");
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
      `  File: a.txt\n  Size: 6\t\tBlocks: 1\nAccess: (0644/-rw-r--r--)\nModify: ${want}\n`,
      "", 0,
    ], `mtime ${ms}`);
  }
});

test("snapshot-pinned texts: trailing stat -c, percent handling, mv same file, ln access", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const runs = [
    ["stat -c", "", "stat: option requires an argument -- 'c'\n", 1],
    ["stat -c '%%s' a.txt", "%6\n", "", 0],
    ["stat -c '%%' a.txt", "%%\n", "", 0],
    ["mv a.txt a.txt", "", "", 0],
    ["ln missing.txt newhard", "", "ln: failed to access 'missing.txt': No such file or directory\n", 1],
    ["cp", "", "cp: missing destination file operand\n", 1],
    ["cp a.txt", "", "cp: missing destination file operand\n", 1],
    ["mv", "", "mv: missing destination file operand\n", 1],
  ];
  for (const [script, out, err, code] of runs) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});

test("readlink -f chain past maxLoopIterations ends the exec with limit name", async () => {
  const { bash, last } = probed({ maxLoopIterations: 3 });
  for (const s of ["ln -s a.txt l4", "ln -s l4 l3", "ln -s l3 l2", "ln -s l2 l1", "ln -s l1 l0"]) {
    assert.equal((await bash.exec(s)).exitCode, 0, s);
  }
  const r = await bash.exec("readlink -f l0");
  assert.deepEqual([r.exitCode, last.status, last.limit, r.stdout], [126, "limit-exceeded", "maxLoopIterations", ""]);
  assert.equal(r.stderr, "bash: readlink: iteration limit exceeded (3)\n");
  const ok = probed({ maxLoopIterations: 10 });
  await ok.bash.exec("ln -s a.txt l4; ln -s l4 l3; ln -s l3 l2; ln -s l2 l1; ln -s l1 l0");
  const r2 = await ok.bash.exec("readlink -f l0");
  assert.deepEqual([r2.stdout, r2.exitCode], ["/home/user/a.txt\n", 0]);
});
