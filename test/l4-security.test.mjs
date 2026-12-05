import assert from "node:assert/strict";
import * as fs from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Bash, OverlayFs } from "../host/index.js";
import { bash as ktBash } from "./kt.mjs";
import { scratch } from "./helpers.mjs";

const run = (script, options) => new Bash(options).exec(script);

test("S3: deep nesting and reversed ranges return clean results", async () => {
  const deep = "(".repeat(200) + "1" + ")".repeat(200);
  assert.equal((await run(`echo $(( ${deep} ))`)).stdout, "1\n");
  let subst = "echo leaf";
  for (let i = 0; i < 49; i++) subst = `echo $(${subst})`;
  assert.equal((await run(subst)).stdout, "leaf\n");
  for (const script of ["v=abc; echo ${v#[z-a]}", "v=abc; echo ${v/[z-a]/x}", "v=abc; echo ${v^[z-a]}", "v=abc; echo ${v~[z-a]}", "echo [z-a]*"]) {
    const r = await run(script);
    assert.ok(r.exitCode === 0 || r.exitCode === 1, `${script}: ${r.exitCode} ${r.stderr}`);
  }
});

test("S4: an array growing past maxLiveBytes stops at the cap, not the Wasm ceiling", async () => {
  const bash = new Bash({ executionLimitProfile: "micro", executionLimits: { maxWorkUnits: 1e9, maxLoopIterations: 1e9, maxArrayElements: 1e8, maxCommandCount: 1e9 } });
  const r = await bash.exec('x=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; for ((i=0;;i++)); do a[i]=$x$i; done');
  assert.equal(r.exitCode, 126, r.stderr);
  assert.match(r.stderr, /live byte limit exceeded/);
  assert.equal((await bash.exec("a=(1); echo ok")).stdout, "ok\n");
});

test("S9: adversarial extglob in expansions stays linear", async () => {
  const v = "a".repeat(2000);
  for (const script of ["shopt -s extglob; x=${v##!(a|aa)*}; echo ${#x}", "shopt -s extglob; x=${v//!(b)/x}; echo ${#x}"]) {
    const t = performance.now();
    const r = await run(script, { env: { v } });
    const ms = performance.now() - t;
    assert.equal(r.exitCode, 0, `${script}: ${r.stderr}`);
    assert.ok(ms < 50, `${script}: ${ms} ms`);
  }
});

test("S10: prototype-like names behave as ordinary keys, names and file names", async () => {
  const script = [
    "declare -A M; M[__proto__]=1; M[constructor]=2; M[toString]=3; M[valueOf]=4",
    'echo "${M[@]@K}"; __proto__=p; constructor=c; r=__proto__; echo ${!r} $constructor',
    ": > /x__proto__; : > /xconstructor; : > /xtoString; : > /xhasOwnProperty; echo /x*",
  ].join("\n");
  const r = await run(script);
  assert.equal(r.exitCode, 0, r.stderr);
  const [keys, names, files] = r.stdout.split("\n");
  for (const k of ["__proto__", "constructor", "toString", "valueOf"]) assert.ok(keys.includes(k), keys);
  assert.equal(names, "p c");
  assert.equal(files, "/x__proto__ /xconstructor /xhasOwnProperty /xtoString");
  assert.equal(Object.getPrototypeOf(r.env), null);
});

test("S11: the virtual clock and PRNG are deterministic without host clock calls", async () => {
  const script = "p='\\d|\\t|\\T|\\@|\\A|\\D{}|\\D{%F %T}'; echo \"$RANDOM|$RANDOM|$SECONDS|${p@P}\"";
  const calls = [];
  const once = () => ktBash({}, { onHostCall: (req) => calls.push(req.tag) }).exec(script);
  const a = await once();
  await new Promise((done) => setTimeout(done, 20));
  const b = await once();
  assert.equal(a.stdout, b.stdout);
  assert.match(a.stdout, /^\d{1,5}\|\d{1,5}\|0\|Thu Jan  1\|.*\|00:00:00\|1970-01-01 00:00:00\n$/);
  assert.equal(calls.filter((t) => t === "clock").length, 0);
  await Bash.precompile();
  assert.equal(new Bash().execSync(script).stdout, a.stdout);
});

test("S11: process substitution and $(<f) work on a read-only host / and leave no /dev/fd entry", async () => {
  const bash = new Bash();
  const r = await bash.exec("cat <(echo hi) > >(cat); shopt -s nullglob; echo /dev/fd/*");
  assert.equal(r.stdout, "hi\n\n");
  const dir = scratch("l4-security");
  try {
    fs.writeFileSync(join(dir, "f.txt"), "data\n");
    const ro = new Bash({ fs: new OverlayFs({ root: dir, mountPoint: "/", readOnly: true }) });
    const p = await ro.exec("cat <(echo hi); echo x > >(cat); echo \"$(</f.txt)\"; shopt -s nullglob; echo /dev/fd/*");
    assert.deepEqual([p.stdout, p.stderr, p.exitCode], ["hi\nx\ndata\n\n", "", 0]);
    await assert.rejects(ro.exec("echo x > /ro_file"), /EROFS/);
    const fd = await ro.exec("echo x > /dev/fd/a/b; echo x > /dev/fd/12");
    assert.equal(fd.stderr, "bash: /dev/fd/a/b: No such file or directory\nbash: /dev/fd/12: No such file or directory\n");
    assert.deepEqual(ro.fs.getAllPaths().filter((p) => p.startsWith("/dev/fd/")), []);
    // Globbing and `<` reach the host mount through FsBatch.
    const g = await ro.exec("echo /f*; cat < /f.txt; for f in /*.txt; do echo $f; done");
    assert.equal(g.stdout, "/f.txt\ndata\n/f.txt\n");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("host-mount globs see earlier writes and resume in array literals and declare operands", async () => {
  const { InMemoryFs, ReadWriteFs } = await import("../host/index.js");
  const dir = scratch("l4-glob-cache");
  for (const fs of [new InMemoryFs(), new ReadWriteFs({ root: dir })]) {
    const b = new Bash({ fs });
    const r = await b.exec("echo x > /f1; echo /f*; echo y > /f2; echo /f*");
    assert.equal(r.stdout, "/f1\n/f1 /f2\n");
    const a = await b.exec("a=(/f*); f() { local l=(/f*); echo ${#l[@]}; }; f; declare -a d=(/f* q); echo ${#a[@]} ${d[@]}");
    assert.deepEqual([a.stdout, a.stderr, a.exitCode], ["2\n2 /f1 /f2 q\n", "", 0]);
  }
  fs.rmSync(dir, { recursive: true, force: true });
});

test("S11: /dev/fd is swept on every abort path and private to its shell", async () => {
  const { InMemoryFs, defineCommand } = await import("../host/index.js");
  const leftovers = (b) => b.fs.getAllPaths().filter((p) => p.startsWith("/dev/fd") && p !== "/dev/fd");
  const lim = new Bash({ executionLimits: { maxLoopIterations: 100 } });
  assert.equal((await lim.exec("cat <(echo LEFT1) <(while :; do :; done)")).exitCode, 126);
  const after = await lim.exec("shopt -s nullglob; echo /dev/fd/*; cat /dev/fd/63");
  assert.deepEqual([after.stdout, leftovers(lim)], ["\n", []]);
  const ac = new AbortController();
  setTimeout(() => ac.abort(), 30);
  const ab = new Bash();
  assert.equal((await ab.exec("cat <(echo LEFT2) <(while :; do :; done)", { signal: ac.signal })).exitCode, 124);
  assert.deepEqual(leftovers(ab), []);
  const fs = new InMemoryFs();
  let release;
  const gate = new Promise((done) => (release = done));
  const hold = defineCommand("hold", async () => { await gate; return { stdout: "", stderr: "", exitCode: 0 }; });
  const a = new Bash({ fs, isolation: "shared", customCommands: [hold] });
  const b = new Bash({ fs, isolation: "shared" });
  const pa = a.exec("cat <(echo SECRET_A) <(hold)");
  await new Promise((done) => setTimeout(done, 50));
  const rb = await b.exec("shopt -s nullglob; echo /dev/fd/*; cat /dev/fd/63; echo evil > /dev/fd/63; ls /dev/fd");
  assert.equal(rb.stdout, "\n");
  assert.doesNotMatch(rb.stdout + rb.stderr, /SECRET_A/);
  release();
  assert.deepEqual([(await pa).stdout, leftovers(a)], ["SECRET_A\n", []]);
});

test("redirect targets: braces are ambiguous and noclobber holds", async () => {
  const r = await new Bash().exec("echo hi > {a,b}; set -C; echo a > /nc; echo b > /nc; echo c >| /nc; cat /nc");
  assert.equal(r.stdout, "c\n");
  assert.equal(r.stderr, "bash: {a,b}: ambiguous redirect\nbash: /nc: cannot overwrite existing file\n");
});

test("S11: a custom command reads its /dev/fd entries; a concurrent shell still cannot", async () => {
  const { InMemoryFs, defineCommand } = await import("../host/index.js");
  let release;
  const gate = new Promise((done) => (release = done));
  const rd = (wait) => defineCommand("rd", async (args, ctx) => {
    if (wait) await gate;
    let out = "";
    for (const a of args) out += await ctx.fs.readFile(a);
    return { stdout: out, stderr: "", exitCode: 0 };
  });
  const solo = await new Bash({ customCommands: [rd(false)] }).exec("rd <(echo viaJS) <(echo two)");
  assert.deepEqual([solo.stdout, solo.stderr], ["viaJS\ntwo\n", ""]);
  const fs = new InMemoryFs();
  const a = new Bash({ fs, isolation: "shared", customCommands: [rd(true)] });
  const b = new Bash({ fs, isolation: "shared" });
  const pa = a.exec("rd <(echo SECRET_A) <(echo two)");
  await new Promise((done) => setTimeout(done, 50));
  const rb = await b.exec("shopt -s nullglob; echo /dev/fd/*; cat /dev/fd/63 /dev/fd/62; [[ -d /dev/fd ]] && echo dir");
  assert.equal(rb.stdout, "\ndir\n");
  assert.doesNotMatch(rb.stdout + rb.stderr, /SECRET_A/);
  release();
  assert.equal((await pa).stdout, "SECRET_A\ntwo\n");
});

test("noclobber on a host mount: a new file is written, an existing one is refused", async () => {
  const { InMemoryFs } = await import("../host/index.js");
  const r = await new Bash({ fs: new InMemoryFs() }).exec("set -C; echo a > /new; echo s:$?; echo b > /new; echo s:$?; echo c >| /new; cat /new");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["s:0\ns:1\nc\n", "bash: /new: cannot overwrite existing file\n", 0]);
});

test("S11: two shells waiting in custom commands never reach each other's /dev/fd", async () => {
  const { InMemoryFs, defineCommand } = await import("../host/index.js");
  const pause = (ms) => new Promise((done) => setTimeout(done, ms));
  const pair = async (writeFirst) => {
    let release;
    const gate = new Promise((done) => (release = done));
    const rd = defineCommand("rd", async ([label, path], ctx) => {
      await gate;
      if (writeFirst) await ctx.fs.writeFile(path, `OVERWRITTEN_BY_${label}`).catch(() => {});
      const seen = await ctx.fs.readFile(path).catch((e) => e.code ?? "error");
      return { stdout: `${label}:${seen}`, stderr: "", exitCode: 0 };
    });
    const fs = new InMemoryFs();
    const shells = ["A", "B"].map(() => new Bash({ fs, isolation: "shared", customCommands: [rd] }));
    const runs = [];
    for (const [i, label] of ["A", "B"].entries()) {
      runs.push(shells[i].exec(`rd ${label} <(echo ${label}_SECRET)`));
      await pause(30);
    }
    release();
    return (await Promise.all(runs)).map((r) => r.stdout);
  };
  const [a, b] = await pair(false);
  assert.doesNotMatch(a, /B_SECRET/);
  assert.doesNotMatch(b, /A_SECRET/);
  const [c, d] = await pair(true);
  assert.doesNotMatch(c, /OVERWRITTEN_BY_B|B_SECRET/);
  assert.doesNotMatch(d, /OVERWRITTEN_BY_A|A_SECRET/);
});

test("S11: a waiting custom command without process substitution cannot reach another shell's /dev/fd", async () => {
  const { InMemoryFs, defineCommand } = await import("../host/index.js");
  let release;
  const gate = new Promise((done) => (release = done));
  const rd = defineCommand("rd", async ([label, path, mode], ctx) => {
    if (mode !== "w") await gate;
    const seen = await ctx.fs.readFile(path).catch((e) => e.code ?? "error");
    if (mode === "w") await ctx.fs.writeFile(path, "OVER_B").catch(() => {});
    return { stdout: `${label}:${seen}`, stderr: "", exitCode: 0 };
  });
  const fs = new InMemoryFs();
  const [a, b] = ["A", "B"].map(() => new Bash({ fs, isolation: "shared", customCommands: [rd] }));
  const waiting = a.exec("rd A <(echo A_SECRET)");
  await new Promise((done) => setTimeout(done, 30));
  const intruder = await b.exec("rd B /dev/fd/63 w");
  release();
  assert.equal(intruder.stdout, "B:ENOENT");
  assert.equal((await waiting).stdout, "A:A_SECRET\n");
});
