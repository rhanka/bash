// L9b S6 direct tests: cp traversal limits (section 5.32 row 12), directory merge and
// metadata (P-L9b-17, section 7 gate 3), stat Modify line, snapshot-pinned texts,
// the readlink -f limit (section 5.32 row 11), and the pending ln-fixture cases
// 16/17/18/22 proved through the JS fs.symlink API (section 2.4 item 6 pattern).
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

test("snapshot-pinned texts: trailing stat -c, percent handling, cp missing operand", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const runs = [
    ["mv a.txt a.txt", "", "", 0],
    ["ln missing.txt newhard", "", "ln: failed to access 'missing.txt': No such file or directory\n", 1],
    ["stat -c", "", "stat: option requires an argument -- 'c'\n", 1],
    ["stat -c '%%s' a.txt", "%6\n", "", 0],
    ["stat -c '%%' a.txt", "%%\n", "", 0],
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

test("readlink -f chain past maxLoopIterations ends the exec with limit name", async () => {
  const chain = [["a.txt", "l4"], ["l4", "l3"], ["l3", "l2"], ["l2", "l1"], ["l1", "l0"]];
  const { bash, last } = probed({ maxLoopIterations: 3 });
  for (const [target, name] of chain) await bash.fs.symlink(target, `/home/user/${name}`);
  const r = await bash.exec("readlink -f l0");
  assert.deepEqual([r.exitCode, last.status, last.limit, r.stdout], [126, "limit-exceeded", "maxLoopIterations", ""]);
  assert.equal(r.stderr, "bash: readlink: iteration limit exceeded (3)\n");
  const ok = probed({ maxLoopIterations: 10 });
  for (const [target, name] of chain) await ok.bash.fs.symlink(target, `/home/user/${name}`);
  const r2 = await ok.bash.exec("readlink -f l0");
  assert.deepEqual([r2.stdout, r2.exitCode], ["/home/user/a.txt\n", 0]);
});

// Review Blocking 1 (PR #123): the visited set holds exact paths, so a newline in a
// link name or target can neither forge a visited hit nor hide a loop close.
test("readlink -f newline name does not forge a visited hit", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  await bash.fs.symlink("a", "/home/user/a\nb");
  await bash.fs.symlink("real.txt", "/home/user/a");
  const r = await bash.exec("readlink -f 'a\nb'");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["/home/user/real.txt\n", "", 0]);
});

test("readlink -f newline-bearing target is followed exactly", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  await bash.fs.symlink("real.txt", "/home/user/a\nb");
  await bash.fs.symlink("a\nb", "/home/user/x");
  const r = await bash.exec("readlink -f x");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["/home/user/real.txt\n", "", 0]);
});

test("readlink -f self-loop with newline name and target closes at status 0", async () => {
  const { bash } = probed({ maxLoopIterations: 5 });
  await bash.fs.symlink("lo\nop", "/home/user/lo\nop");
  const r = await bash.exec("readlink -f 'lo\nop'");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["/home/user/lo\nop\n", "", 0]);
});

test("readlink -f two-link loop with newline names and targets closes exactly", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  await bash.fs.symlink("l\nb", "/home/user/l\na");
  await bash.fs.symlink("l\na", "/home/user/l\nb");
  const r = await bash.exec("readlink -f 'l\na'");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["/home/user/l\na\n", "", 0]);
});

// Review Blocking 2 (PR #123): a live process-substitution path prints in its
// logical `/dev/fd/63` form, never the kernel-private `/dev/fd\0<ns>` key.
test("readlink -f of a process substitution prints the logical /dev/fd/63 form", async () => {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  const r = await bash.exec("readlink -f <(printf x)");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["/dev/fd/63\n", "", 0]);
  assert.equal(r.stdout.includes("\0"), false);
});

// Cases 16/17/18/22 replay-pending on `ln -s` fixtures (S6b): the same steps with
// links built through the JS fs API, exact stdout/stderr/exitCode per step plus the
// final fs link targets (section 2.4 item 5 assertion shape, section 7 gate 3).
async function linkedBash(links) {
  const bash = new Bash({ cwd: "/home/user", files: FILES });
  for (const [target, name] of links) await bash.fs.symlink(target, `/home/user/${name}`);
  return bash;
}

async function runSteps(bash, runs, label) {
  for (const [script, out, err, code] of runs) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [out, err, code], `${label}: ${script}`);
  }
}

test("case 16-readlink-plain proved directly (pending-ln-fixtures-s6b)", async () => {
  const bash = await linkedBash([["a.txt", "syma"]]);
  await runSteps(bash, [
    ["readlink syma", "a.txt\n", "", 0],
    ["readlink a.txt", "", "", 1],
    ["readlink missing", "", "", 1],
    ["readlink syma missing syma", "a.txt\na.txt\n", "", 1],
  ], "16");
  assert.equal(String(await bash.fs.readlink("/home/user/syma")), "a.txt");
});

test("case 17-readlink-canon proved directly (pending-ln-fixtures-s6b)", async () => {
  const bash = await linkedBash([["a.txt", "syma"], ["syma", "chainb"], ["d", "dirlink"], ["nope.txt", "dangling"]]);
  await runSteps(bash, [
    ["readlink -f a.txt", "/home/user/a.txt\n", "", 0],
    ["readlink -f ./a.txt", "/home/user/a.txt\n", "", 0],
    ["readlink -f d/../a.txt", "/home/user/a.txt\n", "", 0],
    ["readlink -f chainb", "/home/user/a.txt\n", "", 0],
    ["readlink -f dirlink/f.txt", "/home/user/dirlink/f.txt\n", "", 0],
    ["readlink -f syma", "/home/user/a.txt\n", "", 0],
    ["readlink -f dangling", "/home/user/nope.txt\n", "", 0],
    ["readlink -f missing.txt", "/home/user/missing.txt\n", "", 0],
  ], "17");
  assert.equal(String(await bash.fs.readlink("/home/user/chainb")), "syma");
  assert.equal(String(await bash.fs.readlink("/home/user/dirlink")), "d");
  assert.equal(String(await bash.fs.readlink("/home/user/dangling")), "nope.txt");
});

test("case 18-readlink-loops proved directly (pending-ln-fixtures-s6b)", async () => {
  const bash = await linkedBash([["loopa", "loopa"], ["lb", "la"], ["la", "lb"]]);
  await runSteps(bash, [
    ["readlink -f loopa", "/home/user/loopa\n", "", 0],
    ["readlink -f la", "/home/user/la\n", "", 0],
    ["readlink -f lb", "/home/user/lb\n", "", 0],
  ], "18");
  assert.equal(String(await bash.fs.readlink("/home/user/loopa")), "loopa");
  assert.equal(String(await bash.fs.readlink("/home/user/la")), "lb");
  assert.equal(String(await bash.fs.readlink("/home/user/lb")), "la");
});

test("case 22-stat-links proved directly (pending-ln-fixtures-s6b)", async () => {
  const bash = await linkedBash([["a.txt", "syma"], ["d", "dlink"], ["missing", "dang"]]);
  await runSteps(bash, [
    ["stat -c '%F %s %n' syma", "regular file 6 syma\n", "", 0],
    ["stat -c '%F %A' dlink", "directory drwxr-xr-x\n", "", 0],
    ["stat dang", "", "stat: cannot stat 'dang': No such file or directory\n", 1],
    ["stat -c '%A' syma", "-rw-r--r--\n", "", 0],
  ], "22");
  assert.equal(String(await bash.fs.readlink("/home/user/syma")), "a.txt");
  assert.equal(String(await bash.fs.readlink("/home/user/dlink")), "d");
  assert.equal(String(await bash.fs.readlink("/home/user/dang")), "missing");
});

