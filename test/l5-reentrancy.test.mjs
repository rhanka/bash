// L5 gate 5, function parts (slice L5-1): overlapping execs keep their functions, locals and options
// apart, and 10 000-deep recursion ends with a limit result, never a trap.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, defineCommand } from "@sentropic/bash";
import { bash as ktBash, dec, enc } from "./kt.mjs";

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

test("S5: stale resume on a suspended function frame returns stale-epoch and leaves state unchanged", () => {
  let engine;
  ktBash({}, { onEngine: (e) => (engine = e) });
  const vfs = engine.Vfs.create(1_000_000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides: [] },
    grants: { customCommands: true },
    customCommands: ["hold"],
    env: [],
    cwd: undefined,
    defaultLayout: false,
    trace: false,
    coverage: false,
  });
  const script = 'x=outer; inner(){ local x=in; hold; echo "1:$x:$1:${FUNCNAME[*]}"; hold; echo "2:$x:$1"; }; outer(){ local x=mid; inner a1; echo "3:$x"; }; outer; echo "top:$x"';
  const f = engine.Fiber.spawn(shell, undefined, { script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false });
  const stepTo = (fn) => { let s = fn(); while (s.tag === "out-of-fuel") s = f.run(10_000n); return s; };
  const thrown = (fn) => { try { fn(); } catch (e) { return e; } assert.fail("did not throw"); };

  const s1 = stepTo(() => f.run(10_000n));
  assert.equal(s1.tag, "host-call");
  assert.equal(s1.val.epoch, 1n);
  assert.equal(thrown(() => f.resume(0n, { tag: "command-exit", val: 99 })).code, "stale-epoch");
  assert.equal(thrown(() => f.resume(2n, { tag: "command-exit", val: 99 })).code, "stale-epoch");

  const s2 = stepTo(() => f.resume(1n, { tag: "command-exit", val: 0 }));
  assert.equal(s2.tag, "host-call");
  assert.equal(s2.val.epoch, 2n);
  assert.equal(thrown(() => f.resume(1n, { tag: "command-exit", val: 77 })).code, "stale-epoch");
  assert.equal(thrown(() => f.resume(3n, { tag: "command-exit", val: 77 })).code, "stale-epoch");

  const done = stepTo(() => f.resume(2n, { tag: "command-exit", val: 0 }));
  assert.equal(done.tag, "done");
  assert.equal(done.val.status, "completed");
  assert.equal(done.val.exitCode, 0);
  assert.equal(dec(f.takeStdout(4096)), "1:in:a1:inner outer\n2:in:a1\n3:mid\ntop:outer\n");
  assert.equal(dec(done.val.env.find((e) => dec(e.name) === "x").value), "outer");
});
