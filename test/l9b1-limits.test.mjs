// L9b-1 gate 6 (S1): output, work, and live-memory limits without partial output, case 59.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, INTERNAL } from "./kt.mjs";

function probed(executionLimits) {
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
  return { bash: new Bash({ executionLimitProfile: "contain", executionLimits, [INTERNAL]: hooks }), last };
}

test("case 59 & S1 limits: output, work, and live budgets fail without partial output", async () => {
  const { bash, last } = probed({ maxOutputSize: 30 });
  for (const [script, wantStdout] of [
    ["env -i A=0123456789012345678901234567890", ""],
    ["basename -a aaaaaaaaaaaaaaa bbbbbbbbbbbbbbbb", ""],
    ["echo pre; basename -a aaaaaaaaaaaaaaa bbbbbbbbbbbb", "pre\n"],
    ["echo pre; env -i A=012345678901234567890123456", "pre\n"],
  ]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.exitCode, last.status, last.limit, r.stdout], [126, "limit-exceeded", "maxOutputSize", wantStdout], script);
    assert.match(r.stderr, /total output size exceeded \(>30 bytes\)/, script);
    assert.deepEqual([(await bash.exec("echo ok")).stdout], ["ok\n"]);
  }
  assert.equal((await bash.exec("env -i A=01234567890123456789012345")).stdout, "A=01234567890123456789012345\n");
  assert.equal((await bash.exec("basename -a aaaaaaaaaaaaaaa bbbbbbbbbbbbb")).stdout, "aaaaaaaaaaaaaaa\nbbbbbbbbbbbbb\n");

  const work = probed({ maxWorkUnits: 40 });
  for (const script of [
    "echo pre; env -i A=1 B=2 C=3 D=4 E=5 F=6 G=7 H=8 I=9 J=10 K=11 L=12 M=13 N=14 O=15",
    "echo pre; basename -a a b c d e f g h i j k l m n o p q r s t u v w x y z",
  ]) {
    const r = await work.bash.exec(script);
    assert.deepEqual([r.exitCode, work.last.limit, r.stdout], [126, "maxWorkUnits", "pre\n"], script);
    assert.equal((await work.bash.exec("echo ok")).stdout, "ok\n");
  }
  const live = probed({ maxLiveBytes: 12_000 });
  const rLive = await live.bash.exec("x=$(printf '%03000d' 0); echo pre; env -i A=$x$x B=$x$x");
  assert.deepEqual([rLive.exitCode, live.last.limit, rLive.stdout], [126, "maxLiveBytes", "pre\n"]);
  assert.equal((await live.bash.exec("echo ok")).stdout, "ok\n");
});
