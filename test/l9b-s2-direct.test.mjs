// L9b S2 direct tests (split part 1: seq+sleep+yes+virtual-clock; the
// base64+printf and date asserts ride in their follow-up patches).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL, internal, module } from "./kt.mjs";
import { Instance } from "../host/core/instance.js";
import { getCommandNames } from "@sentropic/bash";

function probed(executionLimits, extra = {}) {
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
  return { bash: new Bash({ executionLimitProfile: "contain", executionLimits, ...extra, [INTERNAL]: hooks }), last };
}

test("case 25 (S-L9b-1): virtual clock drives SECONDS (date and printf T in follow-ups)", async () => {
  const b = new Bash();
  assert.equal((await b.exec("sleep 3661; echo $SECONDS")).stdout, "3661\n");
  assert.equal((await b.exec("sleep 90; echo $SECONDS")).stdout, "3751\n");
  const bad = await b.exec("sleep 5 abc; echo \"[$?]\"; echo $SECONDS");
  assert.deepEqual(
    [bad.stdout, bad.stderr, bad.exitCode],
    ["[1]\n3751\n", "sleep: invalid time interval 'abc'\n", 0],
  );
  const fresh = new Bash();
  assert.equal((await fresh.exec("sleep 90; echo $SECONDS")).stdout, "90\n");
  // Saturation: a huge suffix product saturates the millisecond total.
  const huge = new Bash();
  assert.equal((await huge.exec("sleep 100000000d; echo $SECONDS")).stdout, "8640000000000\n");
  assert.equal((await huge.exec("sleep 999999999999999999d; echo $SECONDS")).stdout, "18446744073709551\n");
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
});

test("registry: new names, coverage tail and restricted shells", async () => {
  assert.deepEqual(getCommandNames(), [
    "basename", "cat", "cut", "echo", "egrep", "env", "fgrep",
    "grep", "head", "ls", "printf", "pwd", "seq", "sleep", "tail", "wc", "yes",
  ]);
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  assert.equal(names.length, 227);
  for (const id of ["cmd:flag:seq:-w", "cmd:flag:seq:-s"]) {
    assert.ok(names.includes(id), id);
  }
  const restricted = new Bash({ commands: ["seq"] });
  assert.deepEqual(restricted.getCommandNames(), ["seq"]);
  assert.equal((await restricted.exec("seq 2")).stdout, "1\n2\n");
  const missing = await restricted.exec("date -u");
  assert.equal(missing.exitCode, 127);
});
