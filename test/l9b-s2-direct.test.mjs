// L9b S2 direct tests (seq+sleep+yes+virtual-clock+date; the base64 and
// printf asserts ride in their follow-up patch).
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

test("case 25 (S-L9b-1): virtual clock drives date, printf T and SECONDS", async () => {
  const b = new Bash();
  assert.deepEqual(await b.exec("date -u").then((r) => [r.stdout, r.stderr, r.exitCode]),
    ["Thu Jan  1 00:00:00 UTC 1970\n", "", 0]);
  assert.equal((await b.exec("date -u '+%F %T'")).stdout, "1970-01-01 00:00:00\n");
  // printf %(...)T on -1 following sleep rides with the printf follow-up
  // (s2b): the pilot printf here still formats T at the epoch.
  const r = await b.exec("sleep 3661; date -u '+%H:%M:%S'");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["01:01:01\n", "", 0]);
  assert.equal((await b.exec("echo $SECONDS")).stdout, "3661\n");
  assert.equal((await b.exec("date -u '+%H:%M:%S'")).stdout, "01:01:01\n");
  assert.equal((await b.exec("sleep 90; echo $SECONDS")).stdout, "3751\n");
  const bad = await b.exec("sleep 5 abc; echo \"[$?]\"; echo $SECONDS; date -u '+%H:%M:%S'");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["[1]\n3751\n01:02:31\n", "sleep: invalid time interval 'abc'\n", 0]);
  const fresh = new Bash();
  assert.deepEqual(await fresh.exec("date -u").then((r) => [r.stdout, r.stderr, r.exitCode]),
    ["Thu Jan  1 00:00:00 UTC 1970\n", "", 0]);
  assert.equal((await fresh.exec("sleep 90; echo $SECONDS")).stdout, "90\n");
  // Saturation: a huge suffix product saturates the millisecond total.
  assert.equal((await new Bash().exec("sleep 100000000d; echo $SECONDS")).stdout, "8640000000000\n");
  assert.equal((await new Bash().exec("sleep 999999999999999999d; echo $SECONDS")).stdout, "18446744073709551\n");
  // Determinism: the same date/sleep script in two fresh shells is identical.
  const script = "sleep 3661; date -u; date -u -d tomorrow '+%F'";
  assert.equal((await new Bash().exec(script)).stdout, (await new Bash().exec(script)).stdout);
});

test("limits: seq iteration and output, yes caps", async () => {
  // §5.32 row 2: seq has no output CmdLimit, so its over-cap row ends as
  // Fail::Output (checked separately below for the exact text).
  const rows = [
    [{ maxLoopIterations: 1000 }, "seq 2000", "maxLoopIterations"],
    [{ maxOutputSize: 25 }, "seq 20", "maxOutputSize"],
    [{ maxOutputSize: 5 }, "yes abcdefghij", "maxOutputSize"],
    [{ maxStringLength: 25, maxOutputSize: 1000 }, "yes abcdefghijklmnopqrstuvwxy", "maxStringLength"],
    [{ maxLoopIterations: 1000 }, `date -u -d @0 '+${"%Y".repeat(1001)}'`, "maxLoopIterations"],
  ];
  for (const [limits, script, limit] of rows) {
    const p = probed(limits);
    const r = await p.bash.exec(script);
    assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout], [126, "limit-exceeded", limit, ""], script);
    if (script === "seq 20") {
      assert.equal(r.stderr, "bash: pipeline: total output size exceeded (>25 bytes), increase executionLimits.maxOutputSize\n");
    }
    if (script.startsWith("date")) {
      assert.equal(r.stderr, "bash: strftime: iteration limit exceeded (1000)\n");
    }
  }
  // §5.32 row 6: the smaller cap is maxStringLength here, so the text quotes
  // it and N is that cap minus the reserved newline byte.
  const dateStr = probed({ maxStringLength: 10 });
  const r5 = await dateStr.bash.exec("date -u -d @0");
  assert.deepEqual([r5.exitCode, dateStr.last.status, dateStr.last.limit, r5.stdout],
    [126, "limit-exceeded", "maxStringLength", ""]);
  assert.equal(r5.stderr, "bash: strftime: output size limit exceeded (9 bytes)\n");
});

test("registry: new names, coverage tail and restricted shells", async () => {
  assert.deepEqual(getCommandNames(), ["basename", "cat", "cut", "date", "echo", "egrep", "env", "fgrep", "grep", "head", "ls", "printf", "pwd", "seq", "sleep", "tail", "wc", "yes"]);
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const names = engine.coverageFeatures();
  assert.equal(names.length, 231);
  for (const id of ["cmd:flag:seq:-w", "cmd:flag:seq:-s",
    "cmd:flag:date:-d", "cmd:flag:date:-u", "cmd:flag:date:-I", "cmd:flag:date:-R"]) {
    assert.ok(names.includes(id), id);
  }
  const restricted = new Bash({ commands: ["seq"] });
  assert.deepEqual(restricted.getCommandNames(), ["seq"]);
  assert.equal((await restricted.exec("seq 2")).stdout, "1\n2\n");
  const missing = await restricted.exec("date -u");
  assert.equal(missing.exitCode, 127);
});
