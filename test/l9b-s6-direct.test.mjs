// L9b S6 direct tests: cp traversal limits (section 5.32 row 12), directory merge and
// metadata (P-L9b-17, section 7 gate 3), and snapshot-pinned texts.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL } from "./kt.mjs";

const FILES = {
  "/home/user/a.txt": "alpha\n",
  "/home/user/b.txt": "beta\n",
  "/home/user/d/f.txt": "eff\n",
  "/home/user/d/sub/g.txt": "gee\n",
  "/home/user/modefile": { content: "M\n", mode: 384 },
  "/home/user/parent/d/only.txt": "keep\n",
  "/home/user/destdir/keep.txt": "keep\n",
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

test("snapshot-pinned texts: cp missing operand", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const runs = [
    ["cp", "", "cp: missing destination file operand\n", 1],
    ["cp a.txt", "", "cp: missing destination file operand\n", 1],
  ];
  for (const [script, out, err, code] of runs) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], script);
  }
});

test("cp traversal pre-flight: depth and entries limits end the exec with the tree unmutated", async () => {
  const runs = [
    [{ maxTraversalDepth: 1, maxTraversalEntries: 100 }, "maxTraversalDepth"],
    [{ maxTraversalDepth: 100, maxTraversalEntries: 1 }, "maxTraversalEntries"],
    // Entries are judged before depth (section 5.32 row 12).
    [{ maxTraversalDepth: 1, maxTraversalEntries: 1 }, "maxTraversalEntries"],
  ];
  for (const [limits, name] of runs) {
    const { bash, last } = probed(limits);
    const r = await bash.exec("cp -r d copy");
    assert.deepEqual([r.exitCode, last.status, last.limit, r.stdout], [126, "limit-exceeded", name, ""], name);
    assert.equal(r.stderr, `bash: ${name} exceeded\n`, name);
    await assert.rejects(bash.fs.stat("/home/user/copy"), { code: "ENOENT" }, name);
  }
  const ok = probed({ maxTraversalDepth: 2, maxTraversalEntries: 3 });
  const r2 = await ok.bash.exec("cp -r d copy; cat copy/sub/g.txt");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["gee\n", "", 0]);
});

test("cp traversal failure keeps earlier operands and their verbose output", async () => {
  const { bash, last } = probed({ maxTraversalDepth: 1, maxTraversalEntries: 100 });
  const r = await bash.exec("cp -v -r a.txt d destdir");
  assert.deepEqual([r.exitCode, last.limit, r.stdout, r.stderr], [126, "maxTraversalDepth", "'a.txt' -> 'destdir/a.txt'\n", "bash: maxTraversalDepth exceeded\n"]);
  assert.equal((await bash.fs.stat("/home/user/destdir/a.txt")).isFile, true);
  await assert.rejects(bash.fs.stat("/home/user/destdir/d"), { code: "ENOENT" });
});

test("cp directory metadata: fresh destinations are 0755 at epoch, merged ones keep theirs (P-L9b-17)", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  await bash.fs.chmod("/home/user/d", 0o740);
  await bash.fs.utimes("/home/user/d", new Date(0), new Date(123456789000));
  await bash.fs.chmod("/home/user/parent/d", 0o700);
  await bash.fs.utimes("/home/user/parent/d", new Date(0), new Date(987654321000));
  const r = await bash.exec("cp -r d fresh; cp -r d parent");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  const fresh = await bash.fs.stat("/home/user/fresh");
  assert.deepEqual([fresh.mode, fresh.mtime.getTime()], [0o755, 0]);
  const freshSub = await bash.fs.stat("/home/user/fresh/sub");
  assert.deepEqual([freshSub.mode, freshSub.mtime.getTime()], [0o755, 0]);
  const merged = await bash.fs.stat("/home/user/parent/d");
  assert.deepEqual([merged.mode, merged.mtime.getTime()], [0o700, 987654321000]);
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/only.txt")).toString(), "keep\n");
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/f.txt")).toString(), "eff\n");
});


