// L9b S6 direct tests: cp traversal limits (section 5.32 row 12), directory merge and
// metadata (P-L9b-17, section 7 gate 3), and snapshot-pinned texts.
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
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "micro", overrides: [] },
    grants: { customCommands: true, hostFs: true },
    customCommands: [], env: [], cwd: undefined, defaultLayout: false, trace: false, coverage: false,
  });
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

// Fix4 (review Blocking 1 on PR #119): the cp flush must suspend on a yield and
// resume at the chunk boundary, never spin inside the call discarding the yield
// (the condition only clears when control returns to the host). One-unit fuel
// slices yield after at most 16 ticks; the verbose buffer below spans dozens of
// BYTE_CHUNK pieces, so a yield must land mid-flush. `yieldedOutput` counts
// stdout bytes drained while paused, which for cp can only happen after a flush
// chunk was already written.
function fuelProbe(options) {
  let yields = 0;
  let yieldedOutput = 0;
  const last = {};
  const bash = new Bash({
    ...options,
    [INTERNAL]: { onEngine({ Fiber }) {
      let paused = false;
      const wrap = (orig, forceFuel) => function (...args) {
        const step = orig.apply(this, forceFuel ? [1n] : args);
        paused = step.tag === "out-of-fuel";
        if (paused) yields++;
        if (step.tag === "done") Object.assign(last, { status: step.val.status, limit: step.val.limitName });
        return step;
      };
      Fiber.prototype.run = wrap(Fiber.prototype.run, true);
      Fiber.prototype.resume = wrap(Fiber.prototype.resume, false);
      const takeStdout = Fiber.prototype.takeStdout;
      Fiber.prototype.takeStdout = function (max) {
        const bytes = takeStdout.call(this, max);
        if (paused) yieldedOutput += bytes.length;
        return bytes;
      };
    } },
  });
  return { bash, last, get yields() { return yields; }, get yieldedOutput() { return yieldedOutput; } };
}

function flushFixture() {
  const files = {
    "/home/user/d/f.txt": "eff\n",
    "/home/user/d/sub/g.txt": "gee\n",
    "/home/user/destdir/keep.txt": "keep\n",
  };
  const names = [];
  for (let i = 0; i < 64; i++) {
    const name = `a${i}-` + "x".repeat(56) + ".txt";
    names.push(name);
    files[`/home/user/${name}`] = "x\n";
  }
  return { files, names, out: names.map((n) => `'${n}' -> 'destdir/${n}'\n`).join("") };
}

test("cp flush suspends and resumes mid-buffer under one-unit fuel (traversal failure)", async () => {
  const { files, names, out } = flushFixture();
  const probe = fuelProbe({
    executionLimitProfile: "normal",
    executionLimits: { maxTraversalDepth: 1, maxTraversalEntries: 100 },
    cwd: "/home/user", files,
  });
  const r = await probe.bash.exec(`cp -v -r ${names.join(" ")} d destdir`);
  assert.deepEqual([r.exitCode, probe.last.limit, r.stderr], [126, "maxTraversalDepth", "bash: maxTraversalDepth exceeded\n"]);
  assert.equal(r.stdout, out);
  assert.ok(probe.yields > 0, "the flush was sliced by fuel yields");
  assert.ok(probe.yieldedOutput > 0, "a yield landed after flush output was written, before the limit was raised");
  assert.equal((await probe.bash.fs.stat(`/home/user/destdir/${names[0]}`)).isFile, true);
  await assert.rejects(probe.bash.fs.stat("/home/user/destdir/d"), { code: "ENOENT" });
});

test("cp flush suspends and resumes mid-buffer under one-unit fuel (normal completion)", async () => {
  const { files, names, out } = flushFixture();
  const probe = fuelProbe({ cwd: "/home/user", files });
  const r = await probe.bash.exec(`cp -v ${names.join(" ")} missing.txt destdir`);
  assert.deepEqual([r.stdout, r.stderr, r.exitCode],
    [out, "cp: cannot stat 'missing.txt': No such file or directory\n", 1]);
  assert.ok(probe.yields > 0, "the flush was sliced by fuel yields");
  assert.ok(probe.yieldedOutput > 0, "a yield landed after flush output was written");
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


