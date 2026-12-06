// L5 gate 6, slice L5-1 parts: prototype-like names in functions, locals and namerefs (S10), and a
// growing cell stack stopping at maxLiveBytes (S4).
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import { Bash, MountableFs, OverlayFs, ReadWriteFs } from "@sentropic/bash";
import { repoRoot, scratch } from "./helpers.mjs";
import { walk } from "../tools/lib.mjs";

test("L5 gate 6: fiber.rs forbids unsafe_code and non-exempt kernel files contain zero unsafe", () => {
  assert.match(readFileSync(join(repoRoot, "kernel", "src", "fiber.rs"), "utf8"), /^#!\[forbid\(unsafe_code\)\]/m);
  const root = join(repoRoot, "kernel", "src");
  for (const f of walk(root, (p) => p.endsWith(".rs"))) {
    const rel = relative(root, f);
    if (rel.startsWith("mem/") || rel.startsWith("glue/") || rel.startsWith("bindings/")) continue;
    readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      if (!/^\s*\/\//.test(line)) assert.doesNotMatch(line, /\bunsafe\b/, `${rel}:${i + 1}`);
    });
  }
});

test("S10: __proto__, constructor and toString are ordinary function, local, nameref, and {var} names", async () => {
  const script = '__proto__() { local constructor=c; declare -n toString=constructor; echo "$toString:${FUNCNAME[0]}"; }; __proto__; ' +
    "toString() { echo t; }; toString; constructor=1; declare -n hasOwnProperty=constructor; hasOwnProperty=2; echo $constructor; " +
    "exec {__proto__}>/p; echo ok >&$__proto__; exec {__proto__}>&-; cat /p";
  const r = await new Bash().exec(script);
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["c:__proto__\nt\n2\nok\n", "", 0]);
  assert.equal(Object.getPrototypeOf(r.env), null);
  assert.equal(r.env.constructor, "2");
});

test("S4: a cell stack or FdTable growing in micro stops at maxLiveBytes and the shell stays usable", async () => {
  const limits = { maxWorkUnits: 1e9, maxLoopIterations: 1e9, maxCommandCount: 1e9 };
  const bash = new Bash({ executionLimitProfile: "micro", executionLimits: limits });
  const r = await bash.exec("x=$(printf '%0256d' 0); f() { for ((i=0;;i++)); do local v$i=$x$i; done; }; f");
  assert.equal(r.exitCode, 126, r.stderr);
  assert.match(r.stderr, /live byte limit exceeded/);
  assert.equal((await bash.exec("f() { local a=ok; echo $a; }; f")).stdout, "ok\n");
});

test("L5 gate 6.1-6.2: ReadWriteFs and OverlayFs confine traversal and symlinks across <, >, <>, [[ -e/-L ]]", async () => {
  const base = scratch("l5-3b-mount");
  const root = join(base, "root");
  mkdirSync(root, { recursive: true });
  writeFileSync(join(base, "outside.txt"), "SECRET");
  writeFileSync(join(root, "inside.txt"), "ok");
  symlinkSync(join(base, "outside.txt"), join(root, "escape"));
  symlinkSync("inside.txt", join(root, "local-link"));
  const rw = new Bash({ fs: new ReadWriteFs({ root }), cwd: "/" });
  const r = await rw.exec("cat </../../outside.txt; echo a:$?; echo x >/../../outside.txt; echo b:$?; : <>/../../outside.txt; echo c:$?; [[ -e /../../outside.txt ]]; echo d:$?; cat </escape; echo e:$?; cat </local-link; echo f:$?");
  assert.equal(r.exitCode, 0);
  assert.ok(!r.stdout.includes("SECRET"), r.stdout);
  assert.equal(readFileSync(join(base, "outside.txt"), "utf8"), "SECRET");
  const ovNoSym = new Bash({ fs: new OverlayFs({ root, mountPoint: "/m", allowSymlinks: false }), cwd: "/m" });
  assert.notEqual((await ovNoSym.exec("cat </m/local-link")).exitCode, 0);
  const ovSym = new Bash({ fs: new OverlayFs({ root, mountPoint: "/m", allowSymlinks: true }), cwd: "/m" });
  assert.equal((await ovSym.exec("cat </m/local-link")).stdout, "ok");
  assert.notEqual((await ovSym.exec("cat </m/escape")).exitCode, 0);
  assert.equal((await ovSym.exec("[[ -L /m/local-link ]]")).exitCode, 0);
});

test("L5 gate 6.3 (B1, Case 70, V27): read-only OverlayFs rejects std truncating opens with EROFS and returns status 1 on append/user/{var}/<>", async () => {
  const root = scratch("l5-3b-ro");
  writeFileSync(join(root, "exist.txt"), "orig");
  const bash = new Bash({ fs: new OverlayFs({ root, mountPoint: "/ro", readOnly: true }), cwd: "/ro" });
  for (const script of ["echo nope >out.txt", "echo nope >|out.txt", "echo nope &>out.txt", "exec >out.txt"]) {
    await assert.rejects(bash.exec(script), (e) => e instanceof Error && e.message === "EROFS: read-only file system, write '/ro/out.txt'");
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
  }
  const r = await bash.exec(
    "echo a >>exist.txt; echo s1:$?; echo b &>>exist.txt; echo s2:$?; echo c 3>out2.txt; echo s3:$?; " +
      'echo d 3>>exist.txt; echo s4:$?; exec 3>out2.txt; echo s5:$?; echo e {v}>out2.txt; echo "s6:$?:[${v-u}]"; : <>missing.txt; echo s7:$?',
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "s1:1\ns2:1\ns3:1\ns4:1\ns5:1\ns6:1:[u]\ns7:1\n");
  assert.equal(
    r.stderr,
    "bash: exist.txt: Read-only file system\nbash: exist.txt: Read-only file system\n" +
      "bash: out2.txt: cannot open redirect target\nbash: exist.txt: cannot open redirect target\n" +
      "bash: out2.txt: cannot open redirect target\nbash: out2.txt: cannot open redirect target\n" +
      "bash: missing.txt: No such file or directory\n",
  );
  assert.equal(readFileSync(join(root, "exist.txt"), "utf8"), "orig");
  assert.equal((await bash.exec("echo reused")).stdout, "reused\n");
});

test("L5 gate 6.4 (B3): TOCTOU host harness tests post-stat growth, oversized stat with zero reads, and post-stat shrink", async () => {
  const mk = (statSize, payload) => {
    let reads = 0;
    const hostFs = {
      stat: async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: statSize, mtime: new Date(0) }),
      lstat: async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: statSize, mtime: new Date(0) }),
      readFileBuffer: async () => { reads += 1; return payload; },
      writeFile: async () => {},
      appendFile: async () => {},
      readdir: async () => ["f"],
      exists: async () => true,
    };
    return { fs: new MountableFs({ mounts: [{ mountPoint: "/t", filesystem: hostFs }] }), reads: () => reads };
  };
  for (const script of ["cat </t/f", "exec 3<>/t/f", "x=$(</t/f)"]) {
    // (a) post-stat growth: stat says 16, readFileBuffer returns maxInputBytes + 1
    const a = mk(16, new Uint8Array(65).fill(65));
    const ra = await new Bash({ fs: a.fs, executionLimitProfile: "normal", executionLimits: { maxInputBytes: 64 } }).exec(script);
    assert.equal(ra.exitCode, 126, `growth ${script}`);
    assert.match(ra.stderr, /stdin size limit exceeded \(64 bytes\)/);
    // (b) oversized stat (both below and above maxLiveBytes): zero readFileBuffer calls
    for (const statSize of [65, 256 * 1024]) {
      const b = mk(statSize, new Uint8Array(statSize).fill(66));
      const rb = await new Bash({ fs: b.fs, executionLimitProfile: "normal", executionLimits: { maxInputBytes: 64, maxLiveBytes: 128 * 1024 } }).exec(script);
      assert.equal(rb.exitCode, 126, `oversize ${statSize} ${script}`);
      assert.match(rb.stderr, /stdin size limit exceeded \(64 bytes\)/);
      assert.equal(b.reads(), 0, `expected zero readFileBuffer calls for ${script}`);
    }
    // (c) post-stat shrink: stat says 4096, readFileBuffer returns 5 bytes
    const c = mk(4096, new TextEncoder().encode("hello"));
    const rc = await new Bash({ fs: c.fs, executionLimitProfile: "normal" }).exec(`${script}; echo done`);
    assert.equal(rc.exitCode, 0, `shrink ${script}: ${rc.stderr}`);
    assert.ok(rc.stdout.endsWith("done\n"));
  }
});
