// Run with SZBC2_CORE pointing to the unbundled private --features bc2 core.
// The shipped release always runs, including when the private build is absent.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function spawn(module, script, overrides = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = module;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides }, grants: { customCommands: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: true, coverage: true,
  });
  const fiber = engine.Fiber.spawn(shell, undefined, {
    script: enc(script), args: [], env: [], replaceEnv: false, rawScript: false,
  });
  return { fiber, vfs };
}

function run(module, script, fuel, cancelAt, overrides) {
  const { fiber, vfs } = spawn(module, script, overrides);
  const calls = [];
  const reply = { tag: "command-exit", val: 4 };
  let step = fiber.run(fuel);
  for (let i = 0; i < 10000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") {
      step = fiber.run(fuel);
      continue;
    }
    assert.equal(step.tag, "host-call");
    const { epoch, req } = step.val;
    assert.equal(req.tag, "custom-command");
    calls.push(step.val);
    assert.equal(epoch, BigInt(calls.length));
    assert.equal(fiber.run(fuel).tag, "out-of-fuel");
    assert.throws(() => fiber.resume(epoch - 1n, reply), { code: "stale-epoch" });
    assert.throws(() => fiber.resume(epoch, { tag: "completed" }), { code: "bad-state" });
    fiber.pushCallData(epoch, "stdout", enc("kept"));
    if (cancelAt === calls.length) {
      step = { tag: "done", val: fiber.cancel("aborted") };
    } else {
      step = fiber.resume(epoch, reply);
      if (script === "foo" && fuel >= 4096n) assert.equal(step.tag, "done");
    }
    const code = step.tag === "done" ? "bad-state" : "stale-epoch";
    assert.throws(() => fiber.resume(epoch, reply), { code });
  }
  assert.equal(step.tag, "done");
  assert.deepEqual(fiber.run(1n), step);
  return {
    result: step.val, calls, dirty: vfs.takeDirty(),
    out: fiber.takeStdout(65536), err: fiber.takeStderr(65536),
    trace: fiber.takeTrace(1024), coverage: fiber.takeCoverage(4096),
  };
}

function compare(script, status, stdout, cancelAt, overrides) {
  const expected = run(shipped, script, fuels.at(-1), cancelAt, overrides);
  assert.equal(expected.result.exitCode, status);
  assert.equal(dec(expected.out), stdout);
  for (const fuel of fuels) {
    assert.deepEqual(run(shipped, script, fuel, cancelAt, overrides), expected);
    if (candidate) assert.deepEqual(run(candidate, script, fuel, cancelAt, overrides), expected);
  }
  return expected;
}

test("SZ-BC2 S0 preflight completes before the first call", () => {
  for (const script of ["", " \n\t"]) compare(script, 0, "");
  for (const script of ["if", "foo; ("]) {
    const r = compare(script, 2, "");
    assert.match(dec(r.err), /syntax error/);
    assert.equal(r.calls.length, 0);
  }
});

test("SZ-BC2 S0 pending run preserves single and chained epochs through resume and cancel", () => {
  compare("foo", 4, "kept");
  compare("foo\nfoo", 4, "keptkept");
  for (const n of [1, 2]) compare("foo; foo", 124, "kept".repeat(n), n);
});

test("SZ-BC2 command count is checked before dispatch", () => {
  for (const value of [1n, 2n, 3n]) {
    const limit = [{ name: "maxCommandCount", value }];
    const r = compare("foo; foo", value === 1n ? 126 : 4, value === 1n ? "kept" : "keptkept", undefined, limit);
    assert.equal(r.calls.length, value === 1n ? 1 : 2);
    if (value === 1n) assert.equal(r.result.limitName, "maxCommandCount");
  }
});

if (candidate) test("SZ-BC2 selects a single engine and rejects unsupported input before effects", () => {
  const { fiber } = spawn(candidate, "foo");
  assert.equal(fiber.run(0n).tag, "out-of-fuel");
  const r = run(candidate, "foo; case x in x) foo;; esac", 1n);
  assert.equal(r.calls.length, 0);
  assert.equal(r.result.exitCode, 2);
  assert.equal(dec(r.err), "sh2: unsupported\n");
});
