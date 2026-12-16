import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

// Round-1 review resource rows (B1 loops, B2 array operations, B5 pooled
// strings): probed like test/l14a-s5.test.mjs, with the fiber forced to a
// 1-unit fuel slice per run so every out-of-fuel count below is a suspension
// the kernel chose inside the named operation.
const INTERNAL = Symbol.for("@sentropic/bash.internal");
function probed(executionLimits = {}) {
  const last = {}; let yields = 0; let mem = () => 0n;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits,
    [INTERNAL]: {
      onEngine(e) {
        mem = () => e.usage?.().used ?? 0n;
        const w = (orig, force) => function (...a) {
          const r = orig.apply(this, force ? [1n] : a);
          if (r.tag === "out-of-fuel") yields++;
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
        e.Fiber.prototype.run = w(e.Fiber.prototype.run, true); e.Fiber.prototype.resume = w(e.Fiber.prototype.resume, false);
      },
    },
  });
  return { bash, last, get yields() { return yields; }, mem: () => mem() };
}

test("B1: a 100k empty-body loop suspends inside the loop and finishes", async () => {
  const p = probed();
  const r = await p.bash.exec("awk 'BEGIN { for(i=0;i<100000;i++); print i }'");
  assert.deepEqual([r.stdout, r.exitCode], ["100000\n", 0]);
  // The only work outside the loop is one init, one step expression shape and
  // one print; hundreds of suspensions can only land between iterations.
  assert.ok(p.yields > 1000, `yields=${p.yields}`);
});

test("B1: nested loops under 1-unit slices match the unsliced result", async () => {
  const script = "awk 'BEGIN { s=0; for(i=0;i<1000;i++) for(j=0;j<100;j++) s+=i; print s }'";
  const sliced = probed();
  const r = await sliced.bash.exec(script);
  const full = await new Bash({ executionLimitProfile: "normal" }).exec(script);
  assert.deepEqual([r.stdout, r.exitCode], [full.stdout, 0]);
  assert.ok(sliced.yields > 100, `yields=${sliced.yields}`);
});

test("B2: snapshot traversal, mutation during it and whole delete suspend and complete", async () => {
  const p = probed();
  const sum = await p.bash.exec("awk 'BEGIN { for(i=0;i<10000;i++) a[i]=i; s=0; for(k in a) s+=a[k]; delete a; print s, (\"0\" in a) }'");
  assert.deepEqual([sum.stdout, sum.exitCode], ["49995000 0\n", 0]);
  assert.ok(p.yields > 100, `yields=${p.yields}`);
  const before = p.yields;
  const mutate = await p.bash.exec("awk 'BEGIN { for(i=0;i<10000;i++) a[i]=i; n=0; for(k in a) { delete a[k]; n++ } print n, (\"0\" in a), (\"9999\" in a) }'");
  // Snapshot semantics survive suspension: every key is visited once even
  // though each visit deletes it from the live array.
  assert.deepEqual([mutate.stdout, mutate.exitCode], ["10000 0 0\n", 0]);
  assert.ok(p.yields > before + 100, `yields=${p.yields}`);
});

test("B5: NR/FNR string overwrites over 20k records keep live bytes bounded", async () => {
  const p = probed();
  await p.bash.exec("awk 'BEGIN { print 1 }'");
  const before = p.mem();
  const input = `${"x".repeat(256)}\n`.repeat(20_000);
  const r = await p.bash.exec("awk '{ NR=$1; FNR=$1 }'", { stdin: input });
  assert.deepEqual([r.stdout, r.exitCode], ["", 0]);
  assert.ok(p.mem() <= before + 262144n, `mem grew by ${p.mem() - before}`);
});
