// L9b S2 direct tests: virtual clock (case 25, S-L9b-1), limit names
// (spec §5.32 rows claimed by this split part) and registry gates (§7 gates 4–5).
// This PR keeps only seq+sleep+yes+virtual-clock accessors; base64+printf and
// date move to follow-up patches (see tmp/REPORT-fix.md), with their asserts.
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
  // Saturation (case 34 keeps the oracle step fast; the reference really
  // waits): a huge suffix product saturates the millisecond total.
  const huge = new Bash();
  assert.equal((await huge.exec("sleep 100000000d; echo $SECONDS")).stdout, "8640000000000\n");
  assert.equal((await huge.exec("sleep 999999999999999999d; echo $SECONDS")).stdout, "18446744073709551\n");
});

test("limits: seq iteration and output, yes caps", async () => {
  const seqLoop = probed({ maxLoopIterations: 1000 });
  const r1 = await seqLoop.bash.exec("seq 2000");
  assert.deepEqual([r1.exitCode, seqLoop.last.status, seqLoop.last.limit, r1.stdout],
    [126, "limit-exceeded", "maxLoopIterations", ""]);

  // §5.32 row 2: seq has no output CmdLimit; the whole output is built, then
  // the exec output rule ends it as Fail::Output (limitName maxOutputSize).
  const seqOut = probed({ maxOutputSize: 25 });
  const r2 = await seqOut.bash.exec("seq 20");
  assert.deepEqual([r2.exitCode, seqOut.last.status, seqOut.last.limit, r2.stdout],
    [126, "limit-exceeded", "maxOutputSize", ""]);
  assert.equal(r2.stderr, "bash: pipeline: total output size exceeded (>25 bytes), increase executionLimits.maxOutputSize\n");

  const yesOut = probed({ maxOutputSize: 5 });
  const r3 = await yesOut.bash.exec("yes abcdefghij");
  assert.deepEqual([r3.exitCode, yesOut.last.status, yesOut.last.limit, r3.stdout],
    [126, "limit-exceeded", "maxOutputSize", ""]);

  const yesStr = probed({ maxStringLength: 25, maxOutputSize: 1000 });
  const r4 = await yesStr.bash.exec("yes abcdefghijklmnopqrstuvwxy");
  assert.deepEqual([r4.exitCode, yesStr.last.status, yesStr.last.limit, r4.stdout],
    [126, "limit-exceeded", "maxStringLength", ""]);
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
