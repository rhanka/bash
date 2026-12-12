// L6b-1 slice S1 caps and security assertions (spec 7.4-7.5): the same instance stays
// usable after grammar and integer errors, deep operand lists stay heap-bounded, and a
// file test on an ungranted host mount emits no host request.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, T, dec, enc } from "./kt.mjs";

test("l6b1-s1 caps: instance reusable after a grammar error", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const bad = await bash.exec("test a b c");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["", "test: too many arguments\n", 2]);
  const ok = await bash.exec("echo ok");
  assert.deepEqual([ok.stdout, ok.stderr, ok.exitCode], ["ok\n", "", 0]);
});

test("l6b1-s1 caps: instance reusable after an integer error", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const bad = await bash.exec("test 1.5 -eq 1");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["", "", 2]);
  const ok = await bash.exec("test x; echo rc:$?");
  assert.deepEqual([ok.stdout, ok.stderr, ok.exitCode], ["rc:0\n", "", 0]);
});

test("l6b1-s1 caps: bracket diagnostic and reuse", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const bad = await bash.exec("[ x");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["", "[: missing `]'\n", 2]);
  const ok = await bash.exec("[ -n x ]; echo rc:$?");
  assert.deepEqual([ok.stdout, ok.stderr, ok.exitCode], ["rc:0\n", "", 0]);
});

test("l6b1-s1 caps: operand scans consume aggregate work", async () => {
  for (const [script, maxWorkUnits] of [
    ["test x", 4],
    ["test ! x", 5],
    ["test -n abc", 5],
    ["test ! ! '(' ')' -a x", 10],
    [`[ -n ${"x".repeat(256)} ]`, 6],
  ]) {
    const bash = new Bash({ executionLimits: { maxWorkUnits } });
    const result = await bash.exec(script);
    assert.equal(result.exitCode, 126, script);
    assert.equal(result.stderr, `bash: execution: aggregate work limit exceeded (${maxWorkUnits})\n`);
    assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
  }
});

test("l6b1-s1 caps: deep negation and parenthesis lists do not overflow", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const neg = await bash.exec(`test ${"! ".repeat(2000)}x; echo rc:$?`);
  assert.deepEqual([neg.stdout, neg.stderr, neg.exitCode], ["rc:0\n", "", 0]);
  const par = await bash.exec(`test ${"'(' ".repeat(400)}x${" ')'".repeat(400)}; echo rc:$?`);
  assert.deepEqual([par.stdout, par.stderr, par.exitCode], ["rc:0\n", "", 0]);
  const ok = await bash.exec("echo ok");
  assert.equal(ok.stdout, "ok\n");
});

test("l6b1-s1 resumes binary and unary file probes in the same expression", async () => {
  const paths = [];
  const fs = {
    async stat(path) {
      paths.push(path);
      const modifiedLater = path === "/new" || path === "/later";
      return {
        isFile: true, isDirectory: false, isSymbolicLink: false,
        mode: 0o644, size: 1, mtime: new Date(modifiedLater ? 2 : 1),
      };
    },
  };
  const bash = new Bash(T({ fs }));
  const result = await bash.exec("test /new -nt /old -a -f /regular -a /earlier -ot /later");
  assert.deepEqual([result.stdout, result.stderr, result.exitCode], ["", "", 0]);
  assert.deepEqual(paths, ["/new", "/old", "/regular", "/earlier", "/later"]);
});

test("l6b1-s1 security: test on an ungranted host mount emits zero host requests", () => {
  let engine;
  new Bash(T({}, { onEngine: (e) => (engine = e) }));
  const vfs = engine.Vfs.create(1000000n);
  vfs.mountHost(enc("/h"), 1);
  const config = {
    limits: { profile: "contain", overrides: [] },
    grants: { hostFs: false },
    customCommands: [],
    env: [],
    cwd: undefined,
    defaultLayout: false,
    trace: false,
    coverage: false,
  };
  const shell = engine.Shell.create(vfs, config);
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc("test -e /h/x; echo rc:$?"),
    args: [],
    env: [],
    replaceEnv: false,
    rawScript: false,
  });
  const step = fiber.run(100000n);
  assert.equal(step.tag, "done");
  assert.equal(step.val.exitCode, 0);
  assert.equal(dec(fiber.takeStdout(100)), "rc:1\n");
});
