// L5 gate 5, function parts (slice L5-1): overlapping execs keep their functions, locals and options
// apart, and 10 000-deep recursion ends with a limit result, never a trap.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, defineCommand } from "@sentropic/bash";

test("two overlapping execs suspended inside functions never share frames, locals or options", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const hold = defineCommand("hold", async () => {
    await gate;
    return { stdout: "", stderr: "", exitCode: 0 };
  });
  const bash = new Bash({ customCommands: [hold] });
  const a = bash.exec('fn(){ local v=A; set -- a1; hold; echo "a:$v:$1:${FUNCNAME[0]}:$(inner)"; }; inner(){ echo in-a; }; set -u; fn x; echo "a:${v-unset}:$-"');
  const b = bash.exec('fn(){ local v=B; hold; echo "b:$v:$#"; }; fn p q; echo "b:${v-unset}:$-"');
  await new Promise((r) => setTimeout(r, 20));
  release();
  const [ra, rb] = await Promise.all([a, b]);
  assert.deepEqual([ra.stdout, ra.stderr, ra.exitCode], [`a:A:a1:fn:in-a\na:unset:huBs\n`, "", 0]);
  assert.deepEqual([rb.stdout, rb.stderr, rb.exitCode], ["b:B:2\nb:unset:hBs\n", "", 0]);
  const after = await bash.exec("echo ${v-unset}; fn 2>/dev/null; echo $?; inner 2>/dev/null; echo $?");
  assert.equal(after.stdout, "unset\n127\n127\n");
});

test("recursion 10 000 deep returns the maxCallDepth limit result", async () => {
  const bash = new Bash({ executionLimits: { maxCallDepth: 10_000, maxCommandCount: 1_000_000 } });
  const r = await bash.exec("f() { local d=$1; f x; }; f; echo no");
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(r.stderr, "bash: f: maximum recursion depth (10000) exceeded, increase executionLimits.maxCallDepth\n");
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});
