// L9b S2 direct tests (split parts 1-3: seq+sleep+yes+virtual-clock, base64,
// printf; the date asserts ride in their follow-up patch).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";
import { getCommandNames } from "@sentropic/bash";

function probed(executionLimits, extra = {}) {
  const last = {};
  const hooks = { onEngine({ Fiber }) {
    for (const name of ["run", "resume"]) {
      const orig = Fiber.prototype[name];
      Fiber.prototype[name] = function (...args) {
        const r = orig.apply(this, args);
        if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
        return r;
      };
    }
  } };
  return { bash: new Bash({ executionLimitProfile: "contain", executionLimits, ...extra, [INTERNAL]: hooks }), last };
}

test("case 25 (S-L9b-1): virtual clock drives SECONDS and printf T (date in follow-up)", async () => {
  const b = new Bash();
  // §5.11: `%(…)T` on -1 follows the virtual clock, on -2 it stays at the shell start.
  const t = await b.exec("sleep 3661; printf '%(%H:%M:%S)T' -1; printf '|%(%H:%M:%S)T' -2");
  assert.deepEqual([t.stdout, t.stderr, t.exitCode], ["01:01:01|00:00:00", "", 0]);
  assert.equal((await b.exec("echo $SECONDS")).stdout, "3661\n");
  assert.equal((await b.exec("sleep 90; echo $SECONDS")).stdout, "3751\n");
  const bad = await b.exec("sleep 5 abc; echo \"[$?]\"; echo $SECONDS");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["[1]\n3751\n", "sleep: invalid time interval 'abc'\n", 0]);
  const fresh = new Bash();
  assert.equal((await fresh.exec("sleep 90; echo $SECONDS")).stdout, "90\n");
  // Saturation: a huge suffix product saturates the millisecond total.
  assert.equal((await new Bash().exec("sleep 100000000d; echo $SECONDS")).stdout, "8640000000000\n");
  assert.equal((await new Bash().exec("sleep 999999999999999999d; echo $SECONDS")).stdout, "18446744073709551\n");
});

test("limits: seq iteration and output, yes caps", async () => {
  // §5.32 row 2: seq has no output CmdLimit, so its over-cap row ends as
  // Fail::Output (checked separately below for the exact text).
  const rows = [
    [{ maxLoopIterations: 1000 }, "seq 2000", "maxLoopIterations"],
    [{ maxOutputSize: 25 }, "seq 20", "maxOutputSize"],
    [{ maxOutputSize: 5 }, "yes abcdefghij", "maxOutputSize"],
    [{ maxStringLength: 25, maxOutputSize: 1000 }, "yes abcdefghijklmnopqrstuvwxy", "maxStringLength"],
  ];
  for (const [limits, script, limit] of rows) {
    const p = probed(limits);
    const r = await p.bash.exec(script);
    assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout], [126, "limit-exceeded", limit, ""], script);
    if (script === "seq 20") {
      assert.equal(r.stderr, "bash: pipeline: total output size exceeded (>25 bytes), increase executionLimits.maxOutputSize\n");
    }
  }

  const b64Enc = probed({ maxStringLength: 10 });
  const r6 = await b64Enc.bash.exec("base64", { stdin: "abcdefghij" });
  assert.deepEqual([r6.exitCode, b64Enc.last.status, b64Enc.last.limit, r6.stdout],
    [126, "limit-exceeded", "maxStringLength", ""]);
  assert.match(r6.stderr, /^bash: base64: encoded size limit exceeded \(10 bytes\)\n$/);

  // The decoded-size arm shares the string cap with the input cap, so the
  // reachable decode arm here is the output-size one (row 8).
  const b64Dec = probed({ maxOutputSize: 10 }, { cwd: "/home/user", files: { "/home/user/enc.txt": "aGVsbG8gd29ybGQgaGVsbG8=" } });
  const r7 = await b64Dec.bash.exec("base64 -d enc.txt");
  assert.deepEqual([r7.exitCode, b64Dec.last.status, b64Dec.last.limit, r7.stdout],
    [126, "limit-exceeded", "maxOutputSize", ""]);
  assert.match(r7.stderr, /^bash: base64: output size limit exceeded \(10 bytes\)\n$/);

  // Row 7's output-size arm on encode (total incl. newlines over the cap,
  // encoded size and newline count both inside theirs).
  const b64Out = probed({ maxOutputSize: 10, maxStringLength: 1000000, maxArrayElements: 100000 });
  const r8 = await b64Out.bash.exec("base64", { stdin: "abcdefghij" });
  assert.deepEqual([r8.exitCode, b64Out.last.status, b64Out.last.limit, r8.stdout],
    [126, "limit-exceeded", "maxOutputSize", ""]);
  assert.match(r8.stderr, /^bash: base64: output size limit exceeded \(10 bytes\)\n$/);

  // Row 8's wrapped-line arm: the newline count over maxArrayElements.
  const b64Wrap = probed({ maxArrayElements: 2 });
  const r9 = await b64Wrap.bash.exec("base64 -w 4", { stdin: "a".repeat(60) });
  assert.deepEqual([r9.exitCode, b64Wrap.last.status, b64Wrap.last.limit, r9.stdout],
    [126, "limit-exceeded", "maxArrayElements", ""]);
  assert.match(r9.stderr, /^bash: base64: wrapped line limit exceeded \(2\)\n$/);
});

test("registry: new names, coverage tail and restricted shells", async () => {
  assert.deepEqual(getCommandNames(), ["base64", "basename", "cat", "clear", "cut", "dirname", "echo", "egrep", "env", "expr", "fgrep", "grep", "head", "hostname", "ls", "nl", "printenv", "printf", "pwd", "rev", "seq", "sleep", "sort", "tac", "tail", "tee", "tr", "wc", "which", "whoami", "yes"]);
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  assert.equal(names.length, 262);
  for (const id of [
    "cmd:flag:seq:-w", "cmd:flag:seq:-s",
    "cmd:flag:base64:-d", "cmd:flag:base64:-w",
    "cmd:flag:printf:-v",
  ]) {
    assert.ok(names.includes(id), id);
  }
  const restricted = new Bash({ commands: ["seq"] });
  assert.deepEqual(restricted.getCommandNames(), ["seq"]);
  assert.equal((await restricted.exec("seq 2")).stdout, "1\n2\n");
  const missing = await restricted.exec("date -u");
  assert.equal(missing.exitCode, 127);
});
