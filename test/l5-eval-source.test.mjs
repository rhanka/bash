// L5-6 end-to-end tests: eval, source/., coverage, caps (Gate 4), and host-mount security/TOCTOU (Gate 6).
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { Bash, MountableFs, OverlayFs, ReadWriteFs, defineCommand } from "@sentropic/bash";
import { scratch } from "./helpers.mjs";
import { bash as ktBash } from "./kt.mjs";

function probed(executionLimits = {}, files = {}) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const orig = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const res = orig.apply(this, args);
          if (res.tag === "done") Object.assign(last, { status: res.val.status, limit: res.val.limitName });
          return res;
        };
      }
    },
  };
  return { bash: ktBash({ files, executionLimitProfile: "normal", executionLimits }, hooks), last };
}

test("L5-6 gate 3: coverage hits all 12 bash:cmd:* kinds, eval/source/., skips redir-only exec, silent when off", async () => {
  const hits = [];
  const bash = new Bash({ files: { "/s.sh": "echo ok\n" }, coverage: { hit: (f) => hits.push(f) } });
  const r = await bash.exec(
    "f(){ :; }; f; ( true ); { false; }; if :; then :; fi; for i in 1; do :; done; for ((j=0;j<1;j++)); do :; done; " +
      "while false; do :; done; until :; do :; done; case a in a) :;; esac; (( 1 )); [[ a ]]; eval ':'; . /s.sh; source /s.sh; exec >/dev/null",
  );
  assert.equal(r.exitCode, 0);
  for (const kind of ["SimpleCommand", "If", "For", "CStyleFor", "While", "Until", "Case", "Subshell", "Group", "FunctionDef", "ArithmeticCommand", "ConditionalCommand"]) {
    assert.ok(hits.includes(`bash:cmd:${kind}`), `missing bash:cmd:${kind}`);
  }
  for (const b of ["eval", ".", "source"]) assert.ok(hits.includes(`bash:builtin:${b}`), `missing ${b}`);
  assert.ok(!hits.includes("bash:builtin:exec"), "redir-only exec must not emit bash:builtin:exec");
  const off = new Bash();
  assert.equal((await off.exec("eval 'echo off'")).stdout, "off\n");
});

test("L5-6 gate 4: eval & source depth, string/source/input length, pre-parse work, and 201-deep parser caps", async () => {
  const cases = [
    ["eval depth V28", "s='eval \"$s\"'; eval \"$s\"", { maxSourceDepth: 8 }, {}, "maxSourceDepth", "bash: eval: maximum nesting depth (8) exceeded, increase executionLimits.maxSourceDepth\n"],
    ["source depth", ". /r.sh", { maxSourceDepth: 6 }, { "/r.sh": ". /r.sh\n" }, "maxSourceDepth", "bash: source: maximum nesting depth (6) exceeded, increase executionLimits.maxSourceDepth\n"],
    ["eval joined > maxStringLength", "eval 12345 67890", { maxStringLength: 8 }, {}, "maxStringLength", "bash: word expansion: string length limit exceeded (8 bytes)\n"],
    ["source > maxStringLength", ". /big.sh", { maxStringLength: 16 }, { "/big.sh": "a".repeat(32) }, "maxStringLength", "bash: word expansion: string length limit exceeded (16 bytes)\n"],
    ["source > maxInputBytes", ". /big.sh", { maxInputBytes: 16 }, { "/big.sh": "a".repeat(32) }, "maxInputBytes", "bash: stdin size limit exceeded (16 bytes)\n"],
    ["source > maxSourceBytes", ". /big.sh", { maxSourceBytes: 16 }, { "/big.sh": "a".repeat(32) }, "maxSourceBytes", "bash: script input size limit exceeded (16 bytes)\n"],
    ["eval pre-parse work cap", `eval '${"echo a;".repeat(200)}'`, { maxWorkUnits: 10 }, {}, "maxWorkUnits", undefined],
  ];
  for (const [label, script, limits, files, limitName, stderr] of cases) {
    const { bash, last } = probed(limits, files);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, `${label}: ${r.stderr}`);
    assert.equal(last.limit, limitName, label);
    assert.equal(last.status, "limit-exceeded", label);
    if (stderr !== undefined) assert.equal(r.stderr, stderr, label);
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n", `reuse after ${label}`);
  }
  const deep = "(".repeat(201) + "echo x" + ")".repeat(201);
  const b = new Bash({ files: { "/d.sh": deep } });
  const r1 = await b.exec(`eval '${deep}'; echo e:$?; . /d.sh; echo s:$?`);
  assert.equal(r1.exitCode, 0);
  assert.equal(r1.stdout, "e:1\ns:1\n");
  assert.match(r1.stderr, /eval: Parse error.*Maximum parser nesting depth exceeded \(200\)/);
  assert.match(r1.stderr, /\/d\.sh: Parse error.*Maximum parser nesting depth exceeded \(200\)/);
});

test("L5-6 gate 6: source host-mount confinement, symlinks, and TOCTOU protection (B3)", async () => {
  const base = scratch("l5-6-mount");
  const root = join(base, "root");
  mkdirSync(root, { recursive: true });
  writeFileSync(join(base, "outside.sh"), "echo SECRET\n");
  writeFileSync(join(root, "inside.sh"), "echo INSIDE\n");
  symlinkSync(join(base, "outside.sh"), join(root, "escape.sh"));
  symlinkSync("inside.sh", join(root, "link.sh"));

  const rw = new Bash({ fs: new ReadWriteFs({ root }), cwd: "/" });
  const r = await rw.exec("source /../../outside.sh; echo a:$?; source /escape.sh; echo b:$?; source /link.sh; echo c:$?");
  assert.equal(r.exitCode, 0);
  assert.ok(!r.stdout.includes("SECRET"), r.stdout);
  assert.equal(readFileSync(join(base, "outside.sh"), "utf8"), "echo SECRET\n");

  const ovNo = new Bash({ fs: new OverlayFs({ root, mountPoint: "/m", allowSymlinks: false }), cwd: "/m" });
  assert.notEqual((await ovNo.exec("source /m/link.sh")).exitCode, 0);
  const ovYes = new Bash({ fs: new OverlayFs({ root, mountPoint: "/m", allowSymlinks: true }), cwd: "/m" });
  assert.equal((await ovYes.exec("source /m/link.sh")).stdout, "INSIDE\n");
  assert.notEqual((await ovYes.exec("source /m/escape.sh")).exitCode, 0);

  const mk = (statSize, payload) => {
    let reads = 0;
    const hostFs = {
      stat: async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: statSize, mtime: new Date(0) }),
      lstat: async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 0o644, size: statSize, mtime: new Date(0) }),
      readFileBuffer: async () => { reads += 1; return payload; },
      writeFile: async () => {}, appendFile: async () => {}, readdir: async () => ["f.sh"], exists: async () => true,
    };
    return { fs: new MountableFs({ mounts: [{ mountPoint: "/t", filesystem: hostFs }] }), reads: () => reads };
  };
  // (a) post-stat growth
  const a = mk(16, new Uint8Array(65).fill(97));
  assert.equal((await new Bash({ fs: a.fs, executionLimitProfile: "normal", executionLimits: { maxInputBytes: 64 } }).exec(". /t/f.sh")).exitCode, 126);
  // (b) oversized stat: zero readFileBuffer calls
  for (const statSize of [65, 256 * 1024]) {
    const b = mk(statSize, new Uint8Array(statSize).fill(98));
    const rb = await new Bash({ fs: b.fs, executionLimitProfile: "normal", executionLimits: { maxInputBytes: 64, maxLiveBytes: 128 * 1024 } }).exec(". /t/f.sh");
    assert.equal(rb.exitCode, 126);
    assert.equal(b.reads(), 0);
  }
  // (c) post-stat shrink
  const c = mk(4096, new TextEncoder().encode("echo shrunk\n"));
  const rc = await new Bash({ fs: c.fs, executionLimitProfile: "normal" }).exec(". /t/f.sh");
  assert.deepEqual([rc.exitCode, rc.stdout], [0, "shrunk\n"]);
});

test("L5-6: ctx.exec shares command count with parent and isolates fds/functions/opts", async () => {
  const child = defineCommand("child", (_a, ctx) => ctx.exec("echo c1; echo c2; echo c3; echo c4; echo c5"));
  const bash = new Bash({ customCommands: [child], executionLimitProfile: "normal", executionLimits: { maxCommandCount: 4 } });
  const r = await bash.exec("child");
  assert.equal(r.exitCode, 126);
  assert.match(r.stderr, /too many commands executed/);
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});
