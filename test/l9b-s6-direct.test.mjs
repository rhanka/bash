// L9b S6 direct tests: traversal limits (5.32 row 12), directory metadata (P-L9b-17), snapshot texts.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL, dec, enc, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";

const FILES = {
  "/home/user/a.txt": "alpha\n",
  "/home/user/b.txt": "beta\n",
  "/home/user/d/f.txt": "eff\n",
  "/home/user/d/sub/g.txt": "gee\n",
  "/home/user/modefile": { content: "M\n", mode: 384 },
  "/home/user/parent/d/only.txt": "keep\n",
  "/home/user/destdir/keep.txt": "keep\n",
};

// One probe for both uses: `fuel` forces 1-unit run slices (yieldedOutput counts bytes drained while paused).
function probed(executionLimits, fuel = false, extra = {}) {
  const last = {}; let yields = 0, yieldedOutput = 0;
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits, cwd: "/home/user", files: FILES, ...extra,
    [INTERNAL]: { onEngine({ Fiber }) {
      let paused = false;
      const wrap = (orig, force) => function (...args) {
        const r = orig.apply(this, force ? [1n] : args);
        paused = r.tag === "out-of-fuel";
        if (paused) yields++;
        if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
        return r;
      };
      Fiber.prototype.run = wrap(Fiber.prototype.run, fuel);
      Fiber.prototype.resume = wrap(Fiber.prototype.resume, false);
      const takeStdout = Fiber.prototype.takeStdout;
      Fiber.prototype.takeStdout = function (max) { const b = takeStdout.call(this, max); if (paused) yieldedOutput += b.length; return b; };
    } },
  });
  return { bash, last, get yields() { return yields; }, get yieldedOutput() { return yieldedOutput; } };
}

test("snapshot-pinned texts: mv same file, ln access, cp missing operand", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const runs = [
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

test("cp traversal pre-flight: depth and entries limits end the exec with the tree unmutated", async () => {
  const runs = [
    [{ maxTraversalDepth: 1, maxTraversalEntries: 100 }, "maxTraversalDepth"],
    [{ maxTraversalDepth: 100, maxTraversalEntries: 1 }, "maxTraversalEntries"],
    [{ maxTraversalDepth: 1, maxTraversalEntries: 1 }, "maxTraversalEntries"], // entries judged before depth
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
  await bash.fs.chmod("/home/user/d", 0o740); await bash.fs.utimes("/home/user/d", new Date(0), new Date(123456789000));
  await bash.fs.chmod("/home/user/parent/d", 0o700); await bash.fs.utimes("/home/user/parent/d", new Date(0), new Date(987654321000));
  const r = await bash.exec("cp -r d fresh; cp -r d parent");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  for (const [p, mode, mtime] of [["/home/user/fresh", 0o755, 0], ["/home/user/fresh/sub", 0o755, 0], ["/home/user/parent/d", 0o700, 987654321000]]) {
    const s = await bash.fs.stat(p); assert.deepEqual([s.mode, s.mtime.getTime()], [mode, mtime], p);
  }
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/only.txt")).toString(), "keep\n");
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/f.txt")).toString(), "eff\n");
});

test("mv traversal pre-flight: depth and entries limits end the exec with the tree unmoved", async () => {
  const runs = [
    [{ maxTraversalDepth: 1, maxTraversalEntries: 100 }, "maxTraversalDepth"],
    [{ maxTraversalDepth: 100, maxTraversalEntries: 1 }, "maxTraversalEntries"],
    // Entries are judged before depth (section 5.32 row 12).
    [{ maxTraversalDepth: 1, maxTraversalEntries: 1 }, "maxTraversalEntries"],
  ];
  for (const [limits, name] of runs) {
    const { bash, last } = probed(limits);
    const r = await bash.exec("mv d moved");
    assert.deepEqual([r.exitCode, last.status, last.limit, r.stdout], [126, "limit-exceeded", name, ""], name);
    assert.equal(r.stderr, `bash: ${name} exceeded\n`, name);
    assert.equal((await bash.fs.stat("/home/user/d")).isDirectory, true, name);
    await assert.rejects(bash.fs.stat("/home/user/moved"), { code: "ENOENT" }, name);
  }
  const ok = probed({ maxTraversalDepth: 2, maxTraversalEntries: 3 });
  const r2 = await ok.bash.exec("mv d moved; cat moved/sub/g.txt");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["gee\n", "", 0]);
});

test("mv directory metadata: fresh destinations are 0755 at epoch, merged ones keep theirs (P-L9b-17)", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  await bash.fs.chmod("/home/user/d", 0o740);
  await bash.fs.utimes("/home/user/d", new Date(0), new Date(123456789000));
  await bash.fs.chmod("/home/user/parent/d", 0o700);
  await bash.fs.utimes("/home/user/parent/d", new Date(0), new Date(987654321000));
  const r = await bash.exec("mv d parent");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "", 0]);
  const merged = await bash.fs.stat("/home/user/parent/d");
  assert.deepEqual([merged.mode, merged.mtime.getTime()], [0o700, 987654321000]);
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/only.txt")).toString(), "keep\n");
  assert.deepEqual((await bash.fs.readFile("/home/user/parent/d/f.txt")).toString(), "eff\n");
  const mergedSub = await bash.fs.stat("/home/user/parent/d/sub");
  assert.deepEqual([mergedSub.mode, mergedSub.mtime.getTime()], [0o755, 0]);
  await bash.fs.chmod("/home/user/parent/d/sub", 0o740);
  await bash.fs.utimes("/home/user/parent/d/sub", new Date(0), new Date(111111111000));
  const r2 = await bash.exec("mv parent/d/sub freshsub");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["", "", 0]);
  const freshSub = await bash.fs.stat("/home/user/freshsub");
  assert.deepEqual([freshSub.mode, freshSub.mtime.getTime()], [0o755, 0]);
  const r3 = await bash.exec("mv parent/d freshroot");
  assert.deepEqual([r3.stdout, r3.stderr, r3.exitCode], ["", "", 0]);
  const fresh = await bash.fs.stat("/home/user/freshroot");
  assert.deepEqual([fresh.mode, fresh.mtime.getTime()], [0o755, 0]);
});

// Round-2 blocking (PR #109): a cp suspended on a host VfsAccess and then cancelled must
// drop its frame buffers. The operand copies are ~40 kB, so the leak is visible in the
// engine usage after cancel (measured: 43,154 B above the pre-spawn baseline with the
// ManuallyDrop frame, 3,065 B with the folded plain-field frame).
test("cp suspended on a host access releases its buffers when the fiber is cancelled", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(2048n * 65_536n);
  const vfs = engine.Vfs.create(10_000_000n);
  vfs.mountHost(enc("/host"), 1);
  const shell = engine.Shell.create(vfs, { limits: { profile: "micro", overrides: [] }, grants: { customCommands: true, hostFs: true },
    customCommands: [], env: [], cwd: undefined, defaultLayout: false, trace: false, coverage: false });
  const before = engine.usage().used;
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc(`cp /host/${"x".repeat(20_000)}.txt /copy`), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  assert.equal(fiber.run(1_000_000n).tag, "host-call");
  assert.ok(engine.usage().used - before > 40_000n, "the suspended cp holds its operand copies");
  assert.equal(fiber.cancel("aborted").status, "aborted");
  fiber.takeStdout(1 << 20);
  assert.equal(dec(fiber.takeStderr(1 << 20)), "bash: execution aborted\n");
  assert.ok(engine.usage().used - before < 10_000n, "cancel released the suspended cp frame");
});

// Fix4: the cp flush suspends on yield and resumes at the chunk boundary (never spins discarding it);
// 1-unit fuel on a buffer spanning dozens of BYTE_CHUNK pieces must yield mid-flush.
function flushFixture() {
  const files = { "/home/user/d/f.txt": "eff\n", "/home/user/d/sub/g.txt": "gee\n", "/home/user/destdir/keep.txt": "keep\n" };
  const names = Array.from({ length: 64 }, (_, i) => `a${i}-` + "x".repeat(56) + ".txt");
  for (const n of names) files[`/home/user/${n}`] = "x\n";
  return { files, names, out: names.map((n) => `'${n}' -> 'destdir/${n}'\n`).join("") };
}

test("cp flush suspends and resumes mid-buffer under one-unit fuel (traversal failure)", async () => {
  const { files, names, out } = flushFixture();
  const probe = probed({ maxTraversalDepth: 1, maxTraversalEntries: 100 }, true, { files });
  const r = await probe.bash.exec(`cp -v -r ${names.join(" ")} d destdir`);
  assert.deepEqual([r.exitCode, probe.last.limit, r.stderr], [126, "maxTraversalDepth", "bash: maxTraversalDepth exceeded\n"]);
  assert.equal(r.stdout, out);
  assert.ok(probe.yields > 0 && probe.yieldedOutput > 0 && probe.yieldedOutput < r.stdout.length, "a yield landed mid-flush, before the limit was raised");
  assert.equal((await probe.bash.fs.stat(`/home/user/destdir/${names[0]}`)).isFile, true);
  await assert.rejects(probe.bash.fs.stat("/home/user/destdir/d"), { code: "ENOENT" });
});

test("cp flush suspends and resumes mid-buffer under one-unit fuel (normal completion)", async () => {
  const { files, names, out } = flushFixture();
  const probe = probed(undefined, true, { files });
  const r = await probe.bash.exec(`cp -v ${names.join(" ")} missing.txt destdir`);
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, "cp: cannot stat 'missing.txt': No such file or directory\n", 1]);
  assert.ok(probe.yields > 0 && probe.yieldedOutput > 0 && probe.yieldedOutput < r.stdout.length, "a yield landed mid-flush");
});

// Fix2 (review round 2 Blocking 1 on PR #119): the same spin sat on the mv walk
// path of this branch (`flush_now` in `reply_walk`). Under one-unit fuel the mv
// traversal failure must flush the earlier operands' renamed lines by suspending
// and resuming mid-buffer, then raise the limit.
test("mv flush suspends and resumes mid-buffer under one-unit fuel (traversal failure)", async () => {
  const { files, names } = flushFixture();
  const probe = fuelProbe({
    executionLimitProfile: "normal",
    executionLimits: { maxTraversalDepth: 1, maxTraversalEntries: 100 },
    cwd: "/home/user", files,
  });
  const r = await probe.bash.exec(`mv -v ${names.join(" ")} d destdir`);
  const out = names.map((n) => `renamed '${n}' -> 'destdir/${n}'\n`).join("");
  assert.deepEqual([r.exitCode, probe.last.limit, r.stdout, r.stderr], [126, "maxTraversalDepth", out, "bash: maxTraversalDepth exceeded\n"]);
  assert.ok(probe.yields > 0, "the flush was sliced by fuel yields");
  assert.ok(probe.yieldedOutput > 0, "a yield landed after flush output was written, before the limit was raised");
  assert.equal((await probe.bash.fs.stat(`/home/user/destdir/${names[0]}`)).isFile, true);
  await assert.rejects(probe.bash.fs.stat(`/home/user/${names[0]}`), { code: "ENOENT" });
  assert.equal((await probe.bash.fs.stat("/home/user/d")).isDirectory, true);
  await assert.rejects(probe.bash.fs.stat("/home/user/destdir/d"), { code: "ENOENT" });
});

test("mv flush suspends and resumes mid-buffer under one-unit fuel (normal completion)", async () => {
  const { files, names } = flushFixture();
  const probe = fuelProbe({ cwd: "/home/user", files });
  const r = await probe.bash.exec(`mv -v ${names.join(" ")} missing.txt destdir`);
  const out = names.map((n) => `renamed '${n}' -> 'destdir/${n}'\n`).join("");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode],
    [out, "mv: cannot stat 'missing.txt': No such file or directory\n", 1]);
  assert.ok(probe.yields > 0, "the flush was sliced by fuel yields");
  assert.ok(probe.yieldedOutput > 0, "a yield landed after flush output was written");
});

test("ln completes under one-unit fuel through the shared flush", async () => {
  const probe = fuelProbe({ cwd: "/home/user", files: { "/home/user/a.txt": "alpha\n" } });
  const r = await probe.bash.exec("ln -v a.txt hardlink");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["'hardlink' -> 'a.txt'\n", "", 0]);
  assert.ok(probe.yields > 0, "the ln run was sliced by fuel yields");
  assert.equal((await probe.bash.fs.stat("/home/user/hardlink")).isFile, true);
});


