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

test("recursion 10 000 deep reaches depth 10 000, suspends, unwinds and reuses the shell", async () => {
  let outOfFuel = 0, hostCalls = 0, seen = null;
  const leaf = defineCommand("leaf", async (args) => {
    await new Promise((r) => setTimeout(r, 1));
    seen = { depth: Number(args[0]), funcnameLen: Number(args[1]) };
    return { stdout: `leaf:${seen.depth}:${seen.funcnameLen}\n`, stderr: "", exitCode: 0 };
  });
  const bash = ktBash(
    { customCommands: [leaf], executionLimitProfile: "normal", executionLimits: { maxCallDepth: 10_050, maxSourceDepth: 10_050, maxCommandCount: 250_000, maxWorkUnits: 50_000_000 } },
    {
      onEngine({ Fiber }) {
        for (const name of ["run", "resume"]) {
          const orig = Fiber.prototype[name];
          Fiber.prototype[name] = function (...args) {
            const res = orig.apply(this, args);
            if (res.tag === "out-of-fuel") outOfFuel++;
            if (res.tag === "host-call") hostCalls++;
            return res;
          };
        }
      },
    },
  );
  const r = await bash.exec("f() { local d=$1; if [ $d -lt 10000 ]; then f $((d+1)); else leaf $d ${#FUNCNAME[@]}; fi; }; f 1");
  assert.deepEqual([r.exitCode, r.stdout, seen], [0, "leaf:10000:10000\n", { depth: 10_000, funcnameLen: 10_000 }]);
  assert.ok(outOfFuel > 0 && hostCalls > 0);
  const reused = await bash.exec("echo reused");
  assert.deepEqual([reused.stdout, reused.exitCode], ["reused\n", 0]);
});

test("recursion 10 000 deep returns the maxCallDepth limit result and reuses the shell", async () => {
  const last = {};
  const bash = ktBash(
    { executionLimitProfile: "normal", executionLimits: { maxCallDepth: 10_000, maxCommandCount: 250_000, maxWorkUnits: 50_000_000 } },
    {
      onEngine({ Fiber }) {
        const orig = Fiber.prototype.run;
        Fiber.prototype.run = function (...args) {
          const res = orig.apply(this, args);
          if (res.tag === "done") Object.assign(last, { status: res.val.status, limit: res.val.limitName });
          return res;
        };
      },
    },
  );
  const r = await bash.exec("n=0; f() { local d=$n; n=$((n+1)); [ $n -eq 10000 ] && echo reached:$n; f; }; f; echo no");
  assert.deepEqual([r.exitCode, last.limit, r.stdout], [126, "maxCallDepth", "reached:10000\n"]);
  assert.equal(r.stderr, "bash: f: maximum recursion depth (10000) exceeded, increase executionLimits.maxCallDepth\n");
  const reused = await bash.exec("echo reused");
  assert.deepEqual([reused.stdout, reused.exitCode], ["reused\n", 0]);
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

test("L5-6 gate 5: 10 000-deep eval and source reach depth 10 000, suspend, unwind, cap, and reuse", async () => {
  for (const kind of ["eval", "source"]) {
    let outOfFuel = 0, hostCalls = 0, seen = null;
    const leaf = defineCommand("leaf", async (args) => {
      await new Promise((r) => setTimeout(r, 1));
      seen = Number(args[0]);
      return { stdout: `leaf:${kind}:${seen}\n`, stderr: "", exitCode: 0 };
    });
    const last = {};
    const files = kind === "source" ? { "/step.sh": "d=$((d+1)); if (( d < 10000 )); then . /step.sh; else leaf $d; fi\n", "/cap.sh": "n=$((n+1)); [ $n -eq 10000 ] && echo cap:$n; . /cap.sh\n" } : {};
    const bash = ktBash(
      { files, customCommands: [leaf], executionLimitProfile: "normal", executionLimits: { maxCallDepth: 10_050, maxSourceDepth: 10_050, maxCommandCount: 250_000, maxWorkUnits: 50_000_000 } },
      {
        onEngine({ Fiber }) {
          for (const name of ["run", "resume"]) {
            const orig = Fiber.prototype[name];
            Fiber.prototype[name] = function (...args) {
              const res = orig.apply(this, args);
              if (res.tag === "out-of-fuel") outOfFuel++;
              if (res.tag === "host-call") hostCalls++;
              if (res.tag === "done") Object.assign(last, { limit: res.val.limitName });
              return res;
            };
          }
        },
      },
    );
    const script = kind === "eval"
      ? 'd=0; s=\'d=$((d+1)); if (( d < 10000 )); then eval "$s"; else leaf $d; fi\'; eval "$s"'
      : "d=0; . /step.sh";
    const r = await bash.exec(script);
    assert.deepEqual([r.exitCode, r.stdout, seen], [0, `leaf:${kind}:10000\n`, 10_000]);
    assert.ok(outOfFuel > 0 && hostCalls > 0);
    assert.equal((await bash.exec("echo reused")).stdout, "reused\n");

    const capBash = ktBash(
      { files, executionLimitProfile: "normal", executionLimits: { maxSourceDepth: 10_000, maxCommandCount: 250_000, maxWorkUnits: 50_000_000 } },
      { onEngine({ Fiber }) { const orig = Fiber.prototype.run; Fiber.prototype.run = function (...a) { const res = orig.apply(this, a); if (res.tag === "done") Object.assign(last, { limit: res.val.limitName }); return res; }; } },
    );
    const capScript = kind === "eval"
      ? 'n=0; s=\'n=$((n+1)); [ $n -eq 10000 ] && echo cap:$n; eval "$s"\'; eval "$s"'
      : "n=0; . /cap.sh";
    const rc = await capBash.exec(capScript);
    assert.deepEqual([rc.exitCode, last.limit, rc.stdout], [126, "maxSourceDepth", "cap:10000\n"]);
    assert.equal((await capBash.exec("echo reused")).stdout, "reused\n");
  }
});
