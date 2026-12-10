// L9b S5 direct tests for the kept slice after the splits (mkdir, rm).
// The rmdir, touch and mktemp direct tests moved with their commands to
// follow-up branches (see the patches under tmp/). The chmod follow-up
// (branch feat/l9b-s5d-chmod) adds its direct tests below.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";
import { INTERNAL } from "./kt.mjs";

const HOME = "/home/user";

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rm", "chmod"] });
  assert.deepEqual(bash.getCommandNames(), ["chmod", "mkdir", "rm"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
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
