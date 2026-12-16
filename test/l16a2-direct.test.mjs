// L16a-2 direct tests: context grouping (24), VFS/host/lazy/cancel, independent limits, and flag/registry checks (25).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, MountableFs, getCommandNames } from "@sentropic/bash";
import { INTERNAL, enc, bash as ktBash } from "./kt.mjs";
import { ReadWriteFs } from "../host/index.js";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

function probed(executionLimits, fuel = false, files = {}, extra = {}) {
  const last = {}; let yields = 0;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits, cwd: "/", files, ...extra,
    [INTERNAL]: { onEngine({ Fiber }) {
      for (const m of ["run", "resume"]) {
        const orig = Fiber.prototype[m];
        Fiber.prototype[m] = function (...args) {
          const r = orig.apply(this, fuel && m === "run" ? [1n] : args);
          if (r.tag === "out-of-fuel") yields++;
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
      }
    } },
  });
  return { bash, last, get yields() { return yields; } };
}

test("24a: empty-side and mixed context grouping and low-fuel chunk/snake/flush resume", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/", files: { "/a": "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n", "/b": "1X\n2\n3X\n", "/e": "" } });
  const c1 = await bash.exec("diff -c e a");
  assert.deepEqual([c1.exitCode, c1.stderr], [1, ""]);
  assert.ok(c1.stdout.startsWith("*** e\n--- a\n***************\n*** 0 ****\n--- 1,10 ----\n+ 1\n"));
  const c2 = await bash.exec("diff -c a b");
  assert.deepEqual([c2.exitCode, c2.stderr], [1, ""]);
  assert.ok(c2.stdout.includes("! 1\n  2\n! 3\n"));
  const eq = "z".repeat(20_000) + "\n";
  const p = probed({}, true, { "/big1": eq + "old\n", "/big2": eq + "new\n" });
  const r = await p.bash.exec("diff -u big1 big2");
  assert.deepEqual([r.exitCode, r.stderr, r.stdout], [1, "", `--- big1\n+++ big2\n@@ -1,2 +1,2 @@\n ${eq}-old\n+new\n`]);
  assert.ok(p.yields >= 5, `expected low-fuel yields, got ${p.yields}`);
});

test("24b: VFS host grant/deny, lazy file, unused/RHS/NUL/empty guards, and cancellation", async () => {
  const dir = mkdtempSync(join(process.cwd(), "tmp", "l16a2-host-"));
  try {
    writeFileSync(join(dir, "h1"), "a".repeat(20_000) + "\n1\n");
    writeFileSync(join(dir, "h2"), "a".repeat(20_000) + "\n2\n");
    writeFileSync(join(dir, "secret"), "secret\n");
    const calls = [];
    const denied = ktBash({ fs: new ReadWriteFs({ root: dir }), cwd: "/" }, {
      onHostCall() { calls.push("host"); },
      onEngine(e) { const c = e.Shell.create; e.Shell.create = (v, cfg) => c(v, { ...cfg, grants: {} }); },
    });
    const dr = await denied.exec("diff h1 h2");
    assert.deepEqual([dr.exitCode, dr.stdout, dr.stderr, calls.length], [2, "", "diff: h1: No such file or directory\n", 0]);
    let seen = [];
    const fsCalls = { readFileBuffer: async (p) => { seen.push(p); if (p === "/missing") throw Object.assign(new Error("ENOENT"), { code: "ENOENT" }); return enc(p === "/a" ? "x\n" : "y\n"); } };
    const guard = new Bash({ fs: fsCalls, cwd: "/" });
    assert.equal((await guard.exec("diff /a /b /third")).exitCode, 1);
    assert.deepEqual(seen, ["/a", "/b"]);
    seen = [];
    assert.deepEqual((await guard.exec("diff /missing /rhs")).exitCode, 2);
    assert.deepEqual(seen, ["/missing"]);
    seen = [];
    assert.deepEqual((await guard.exec("diff '' /rhs")).exitCode, 2);
    assert.deepEqual((await guard.exec("diff $'a\\0b' /rhs")).exitCode, 2);
    assert.deepEqual(seen, []);
    const allowed = new Bash({ fs: new ReadWriteFs({ root: dir }), cwd: "/" });
    const ok = await allowed.exec("diff -u h1 h2");
    assert.deepEqual([ok.exitCode, ok.stderr], [1, ""]);
    assert.ok(ok.stdout.endsWith("-1\n+2\n"));
    const lazy = new Bash({ cwd: "/", files: { "/laz": async () => "lazy\n", "/raw": "raw\n" } });
    assert.deepEqual((await lazy.exec("diff laz raw")).stdout, "1c1\n< lazy\n---\n> raw\n");
    const mfs = new MountableFs({ base: new InMemoryFs({ "/a": "m1\n" }), mounts: [{ mountPoint: "/kv", filesystem: new InMemoryFs({ "/b": "m2\n" }) }] });
    assert.equal((await new Bash({ fs: mfs, cwd: "/" }).exec("diff /a /kv/b")).stdout, "1c1\n< m1\n---\n> m2\n");
    let started; const waitStart = new Promise((r) => { started = r; });
    const slow = new Bash({ cwd: "/", fs: { readFileBuffer: async () => { started(); await new Promise((r) => setTimeout(r, 2000)); return enc("x"); } } });
    const ac = new AbortController();
    const pending = slow.exec("diff /x /y", { signal: ac.signal });
    await waitStart; ac.abort();
    const ab = await pending;
    assert.deepEqual([ab.exitCode, ab.stdout], [124, ""]);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("24c: independent limits (input orders, double stdin, line, trace, live, output, work)", async () => {
  const files = { "/f2": "ab", "/l4": "1\n2\n3\n4\n", "/a1": "x\n", "/d4": "1\n2\n3\n4\n", "/d4b": "a\nb\nc\nd\n", "/big": "x".repeat(4096) + "\n" };
  const inOk = probed({ maxInputBytes: 6, maxStringLength: 1048576 }, false, files);
  assert.equal((await inOk.bash.exec("diff - -", { stdin: "123456" })).exitCode, 0);
  assert.equal((await inOk.bash.exec("diff - /f2", { stdin: "1234" })).exitCode, 1);
  assert.equal((await inOk.bash.exec("diff /f2 -", { stdin: "1234" })).exitCode, 1);
  for (const [cmd, stdin] of [["diff - /f2", "12345"], ["diff /f2 -", "12345"]]) {
    const p = probed({ maxInputBytes: 6, maxStringLength: 1048576 }, false, files);
    const r = await p.bash.exec(cmd, { stdin });
    assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout], [126, "limit-exceeded", "maxInputBytes", ""]);
    assert.equal(r.stderr, "bash: diff: aggregate input size limit exceeded (6 bytes)\n");
    assert.equal((await p.bash.exec("echo ok")).stdout, "ok\n");
  }
  const lineLim = probed({ maxArrayElements: 3 }, false, files);
  const rl = await lineLim.bash.exec("diff l4 a1");
  assert.deepEqual([rl.exitCode, lineLim.last.limit, rl.stderr], [126, "maxArrayElements", "bash: diff: line count limit exceeded (3)\n"]);
  const trLim = probed({ maxArrayElements: 12 }, false, files);
  assert.equal((await trLim.bash.exec("diff d4 d4")).exitCode, 0);
  const rt = await trLim.bash.exec("diff d4 d4b");
  assert.deepEqual([rt.exitCode, trLim.last.limit, rt.stderr], [126, "maxArrayElements", "bash: diff: edit trace limit exceeded (12)\n"]);
  const outLim = probed({ maxOutputSize: 20 }, false, files);
  const ro0 = await outLim.bash.exec("diff d4 d4b");
  assert.deepEqual([ro0.exitCode, outLim.last.limit, ro0.stdout, ro0.stderr], [126, "maxOutputSize", "", "bash: diff: output size limit exceeded (20 bytes)\n"]);
  const ro = await outLim.bash.exec("echo x; diff d4 d4b");
  assert.deepEqual([ro.exitCode, outLim.last.limit, ro.stdout], [126, "maxOutputSize", "x\n"]);
  const strLim = probed({ maxOutputSize: 1000, maxStringLength: 10 }, false, files);
  const rs = await strLim.bash.exec("diff a1 f2");
  assert.deepEqual([rs.exitCode, strLim.last.limit, rs.stderr], [126, "maxStringLength", "bash: diff: output size limit exceeded (10 bytes)\n"]);
  const helpLim = probed({ maxOutputSize: 10 }, false, files);
  assert.deepEqual([(await helpLim.bash.exec("diff --help")).exitCode, helpLim.last.limit], [126, "maxOutputSize"]);
  const workLim = probed({ maxWorkUnits: 12 }, false, files);
  const rw = await workLim.bash.exec("diff d4 d4b");
  assert.deepEqual([rw.exitCode, workLim.last.limit], [126, "maxWorkUnits"]);
  const liveLim = probed({ maxLiveBytes: 8192 }, false, files);
  const rm = await liveLim.bash.exec("diff big l4");
  assert.deepEqual([rm.exitCode, liveLim.last.limit], [126, "maxLiveBytes"]);
  assert.equal((await liveLim.bash.exec("echo ok")).stdout, "ok\n");
});

test("25: all 13 flags hit coverage and filtered registry isolates diff", async () => {
  const hits = new Set();
  const flags = ["--normal", "-u", "--unified", "-c", "--context", "-q", "--brief", "-s", "--report-identical-files", "-i", "--ignore-case", "--help", "--version"];
  const bash = new Bash({ cwd: "/", files: { "/a": "A\n", "/b": "a\n" }, coverage: { hit: (f) => { if (f.startsWith("cmd:flag:diff:")) hits.add(f); } } });
  for (const f of flags) await bash.exec(`diff ${f} a b`);
  assert.deepEqual([...hits].sort(), flags.map((f) => `cmd:flag:diff:${f}`).sort());
  assert.equal(getCommandNames().filter((n) => n === "diff").length, 1);
  assert.deepEqual(new Bash({ commands: ["diff"] }).getCommandNames(), ["diff"]);
  const onlyEcho = new Bash({ commands: ["echo"] });
  assert.deepEqual(onlyEcho.getCommandNames(), ["echo"]);
  assert.equal((await onlyEcho.exec("diff a b")).exitCode, 127);
});

test("27: a long short-option cluster is charged work and stays bounded", async () => {
  const files = { "/a": "A\n", "/b": "a\n" };
  const cluster = `-${"i".repeat(20_000)}`;
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/", files });
  const v = await bash.exec(`diff ${cluster} --version`);
  assert.deepEqual([v.stdout, v.stderr, v.exitCode], ["diff (just-bash)\n", "", 0]);
  const eq = await bash.exec(`diff ${cluster} a b`);
  assert.deepEqual([eq.stdout, eq.stderr, eq.exitCode], ["", "", 0]);
  const bounded = probed({ maxWorkUnits: 1000 }, false, files);
  const r = await bounded.bash.exec(`diff ${cluster} a b`);
  assert.deepEqual([r.exitCode, bounded.last.status, bounded.last.limit, r.stdout], [126, "limit-exceeded", "maxWorkUnits", ""]);
});

test("28: a folded line longer than one step flushes in checkpoints", async () => {
  const n = 40_000;
  const hi = "AaBb".repeat(n / 4), lo = "aabb".repeat(n / 4);
  const p = probed({}, true, { "/l1": hi, "/l2": lo });
  const r = await p.bash.exec("diff -i l1 l2");
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "", ""]);
  assert.ok(p.yields >= 30, `expected checkpoints inside the key flush, got ${p.yields}`);
  const q = probed({}, true, { "/l1": hi, "/l2": `${lo.slice(0, -1)}c` });
  const d = await q.bash.exec("diff -i l1 l2");
  assert.deepEqual([d.exitCode, d.stderr], [1, ""]);
  assert.ok(d.stdout.startsWith("1c1\n< "));
});

test("29: a long option cluster suspends inside the scan and resumes", async () => {
  const files = { "/a": "A\n", "/b": "a\n" };
  const short = probed({}, true, files);
  const s = await short.bash.exec(`diff -${"i".repeat(4_096)} --version`);
  assert.deepEqual([s.stdout, s.stderr, s.exitCode], ["diff (just-bash)\n", "", 0]);
  const long = probed({}, true, files);
  const l = await long.bash.exec(`diff -${"i".repeat(20_000)} --version`);
  assert.deepEqual([l.stdout, l.stderr, l.exitCode], ["diff (just-bash)\n", "", 0]);
  assert.ok(long.yields > short.yields, `a cluster past one step must checkpoint: ${short.yields} then ${long.yields}`);
});

test("30: a finished diff run gives the frame's budget handles back", async () => {
  const files = { "/a": "x\n", "/b": "x\n" };
  let engine;
  const bash = new Bash({ executionLimitProfile: "normal", cwd: "/", files, [INTERNAL]: { onEngine: (e) => { engine = e; } } });
  await bash.exec("diff a b");
  const first = engine.usage().used;
  for (let i = 0; i < 25; i++) await bash.exec("diff a b");
  const grew = engine.usage().used - first;
  assert.equal(grew, 0n, `live bytes grew by ${grew} over 25 runs`);
});

test("31: option scan work is the same at one unit of fuel and in one slice", async () => {
  const files = { "/a": "A\n", "/b": "a\n" };
  const afterLong = `diff --ignore-case -${"i".repeat(20_000)} --version`;
  const twoWords = `diff -${"i".repeat(16_000)} -${"i".repeat(16_000)} --version`;
  // B2: the word that follows a long option is charged, so the cap still bounds a whole cluster.
  for (const fuel of [true, false]) {
    const capped = probed({ maxWorkUnits: 1000 }, fuel, files);
    const r = await capped.bash.exec(afterLong);
    assert.deepEqual([r.exitCode, capped.last.status, capped.last.limit, r.stdout, /work/.test(r.stderr)], [126, "limit-exceeded", "maxWorkUnits", "", true]);
  }
  // B2: a word that fits in one window still takes its own checkpoint, whatever the slice buys.
  for (const cmd of [afterLong, twoWords]) {
    const low = probed({}, true, files);
    const l = await low.bash.exec(cmd);
    const single = probed({}, false, files);
    const s = await single.bash.exec(cmd);
    assert.deepEqual([l.stdout, l.stderr, l.exitCode], ["diff (just-bash)\n", "", 0]);
    assert.deepEqual([s.stdout, s.stderr, s.exitCode], [l.stdout, l.stderr, l.exitCode]);
    assert.ok(low.yields >= 2, `expected a checkpoint per word, got ${low.yields}`);
  }
});
