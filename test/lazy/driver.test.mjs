import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { KernelPoisonedError } from "../../host/core/errors.js";

// Driver tests inject a fiber, so there is no generated kernel to load in this worktree.
const generated = Object.fromEntries(Object.entries({
  "kernel.js": 'export const instantiate = () => { throw new Error("Unexpected production kernel"); };',
  "commands.js": "export const COMMAND_NAMES = [];",
}).map(([file, source]) => [new URL(`../../dist/js/kernel/${file}`, import.meta.url).href, source]));
register(`data:text/javascript,${encodeURIComponent(`
  const generated = ${JSON.stringify(generated)};
  export function resolve(specifier, context, next) {
    const source = context.parentURL && generated[new URL(specifier, context.parentURL).href];
    if (source) {
      return { url: 'data:text/javascript,' + encodeURIComponent(source), shortCircuit: true };
    }
    return next(specifier, context);
  }
`)}`, import.meta.url);

const { execLoop, now, runAsync, runSync } = await import("../../host/core/driver.js");
const { Instance } = await import("../../host/core/instance.js");

const load = { tag: "load-module", val: { epoch: 17n, mask: 3 } };
const done = (status = "completed", exitCode = 0) => ({ tag: "done", val: { status, exitCode, env: [] } });
const bytes = (value) => new TextEncoder().encode(value);

function setup({ installer, steps = [load, done()], onHostCall = () => assert.fail("unexpected host call") } = {}) {
  const events = [];
  let index = 0;
  let stderr = new Uint8Array();
  const fiber = {
    run(fuel) { events.push(["run", fuel]); return steps[index++]; },
    resume(epoch, outcome, work) {
      assert.equal(this, fiber);
      events.push(["resume", epoch, outcome, work]);
      if (epoch === 17n && outcome.tag === "failed") {
        stderr = bytes("bash: command module unavailable\n");
        return done("completed", 126);
      }
      return steps[index++];
    },
    cancel(reason) { events.push(["cancel", reason]); return done(reason, 124).val; },
    writeStdin() {},
    takeStdout() { return new Uint8Array(); },
    takeStderr() { const value = stderr; stderr = new Uint8Array(); return value; },
    [Symbol.dispose]() { events.push(["dispose"]); },
  };
  const inst = {
    engine: { Fiber: { spawn: () => fiber } },
    installer,
    check() { if (this.poisoned) throw new KernelPoisonedError(); },
    call(fn) { this.check(); return fn(); },
    poison() { this.poisoned = true; events.push(["poison"]); },
    onPoison() {},
  };
  const B = {
    holder: { attachNow: () => inst },
    headroom: 1024,
    initialEnv: {},
    limits: { maxStringLength: 1024, maxExecutionTimeMs: 60_000, maxLiveBytes: 1024 },
    hooks: { onHostCall },
    fetchHandler: () => assert.fail("unexpected fetch"),
    mounts: new Map(),
  };
  function run(options = {}) {
    return execLoop(B, "yq", { env: [], args: [], stdin: new Uint8Array(), ...options });
  }
  return { B, events, inst, run };
}

test("a private wait resumes the same fiber with the same epoch and zero host work", async () => {
  const signal = new AbortController().signal;
  const deadline = now() + 60_000;
  const { events, run } = setup({ installer: {
    async ensure(mask, options) {
      assert.equal(mask, 3);
      assert.deepEqual(options, { signal, deadline });
      return { ok: true };
    },
  } });
  assert.equal((await runAsync(run({ signal, deadline }))).exitCode, 0);
  assert.deepEqual(events, [["run", 2048n], ["resume", 17n, { tag: "completed" }, 0n], ["dispose"]]);
});

test("an unavailable asset sends the empty ABI failure payload", async () => {
  const { events, run } = setup({ installer: { async ensure() { return { ok: false, kind: "unavailable" }; } } });
  const result = await runAsync(run());
  assert.equal(result.exitCode, 126);
  assert.equal(result.stderr, "bash: command module unavailable\n");
  assert.deepEqual(events, [["run", 2048n], ["resume", 17n, { tag: "failed", val: new Uint8Array() }, 0n], ["dispose"]]);
});

for (const reason of ["aborted", "deadline"]) {
  test(`installer ${reason} cancels without replying to the module epoch`, async () => {
    const { events, run } = setup({ installer: { async ensure() { return { ok: false, kind: reason }; } } });
    assert.equal((await runAsync(run())).exitCode, 124);
    assert.deepEqual(events, [["run", 2048n], ["cancel", reason], ["dispose"]]);
  });
}

test("an exec deadline that elapses after installation wins before resume", async (t) => {
  const realClock = Object.getOwnPropertyDescriptor(globalThis, "performance");
  let time = 10;
  Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => time } });
  t.after(() => Object.defineProperty(globalThis, "performance", realClock));
  const { events, run } = setup({ installer: { async ensure() { time = 100; return { ok: true }; } } });
  assert.equal((await runAsync(run({ deadline: 100 }))).exitCode, 124);
  assert.deepEqual(events, [["run", 2048n], ["cancel", "deadline"], ["dispose"]]);
});

test("caller abort after an unavailable result also wins before resume", async () => {
  const abort = new AbortController();
  const { events, run } = setup({ installer: { async ensure() {
    abort.abort();
    return { ok: false, kind: "unavailable" };
  } } });
  assert.equal((await runAsync(run({ signal: abort.signal }))).exitCode, 124);
  assert.deepEqual(events, [["run", 2048n], ["cancel", "aborted"], ["dispose"]]);
});

test("a missing installer poisons the store and returns a fatal result", async () => {
  const { events, run } = setup();
  const result = await runAsync(run());
  assert.equal(result.fatal, true);
  assert.equal(result.exitCode, 1);
  assert.deepEqual(events, [["run", 2048n], ["poison"]]);
});

test("installer poison returns the existing fatal result", async () => {
  const { events, inst, run } = setup({ installer: { async ensure() {
    inst.poison();
    throw new KernelPoisonedError();
  } } });
  assert.equal((await runAsync(run())).fatal, true);
  assert.deepEqual(events, [["run", 2048n], ["poison"]]);
});

test("sync driver links precompiled modules without accessing the promise", () => {
  const { events, run } = setup({ installer: {
    ensure() { assert.fail("unexpected asynchronous install"); },
    ensureSync(mask) { assert.equal(mask, 3); return { ok: true }; },
  } });
  assert.equal(runSync(run()).exitCode, 0);
  assert.deepEqual(events, [["run", 2048n], ["resume", 17n, { tag: "completed" }, 0n], ["dispose"]]);
});

test("out-of-fuel and ordinary host calls keep their existing routes", () => {
  const req = { tag: "entropy", val: 4 };
  const calls = [];
  const { events, run } = setup({
    steps: [{ tag: "out-of-fuel" }, { tag: "host-call", val: { epoch: 5n, req } }, done()],
    onHostCall: (call) => calls.push(call),
  });
  assert.equal(runSync(run()).exitCode, 0);
  assert.deepEqual(calls, [req]);
  assert.deepEqual(events, [["run", 2048n], ["run", 2048n], ["resume", 5n, { tag: "denied" }, undefined], ["dispose"]]);
});

test("a module wait invalidates the previous filesystem read snapshot", async () => {
  const path = bytes("/data");
  const read = (offset) => ({ tag: "read-file", val: { path, offset, len: 1 } });
  const batch = (epoch, ops) => ({ tag: "host-call", val: { epoch, req: { tag: "fs-batch", val: { mountId: 1, ops } } } });
  const calls = [];
  const { B, events, run } = setup({
    installer: { async ensure() { return { ok: true }; } },
    steps: [batch(1n, [{ tag: "stat", val: path }, read(0n)]), load, batch(2n, [read(1n)]), done()],
    onHostCall: (req) => calls.push(req.tag),
  });
  let reads = 0;
  B.mounts.set(1, {
    stat: async () => ({ size: 2, mode: 0o644, mtime: new Date(0) }),
    readFileBuffer: async () => ++reads === 1 ? bytes("ab") : bytes("cd"),
  });
  assert.equal((await runAsync(run())).exitCode, 0);
  assert.equal(reads, 2);
  assert.deepEqual(calls, ["fs-batch", "fs-batch"]);
  const reply = (epoch) => events.find(([event, id]) => event === "resume" && id === epoch)[2];
  assert.deepEqual(reply(1n).val[1].val.val, bytes("a"));
  assert.deepEqual(reply(2n).val[0].val.val, bytes("d"));
});

test("Instance preserves primary and shim routing and passes the exact split bitmask", () => {
  const minimalWasm = Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0);
  const main = new WebAssembly.Module(minimalWasm);
  const options = [];
  const slot = {};
  const kernel = {
    shims: { "adapter.wasm": minimalWasm },
    instantiate(module, _imports, _instantiate, opts) {
      assert.equal(module("main.core.wasm"), main);
      assert.notEqual(module("adapter.wasm"), main);
      assert.equal(module("adapter.wasm"), module("adapter.wasm"));
      assert.throws(() => module("m-yq.wasm"), /unknown module/);
      options.push(opts);
      return { engine: {}, _util: { stop() {} } };
    },
  };
  assert.equal(new Instance(main, { kernel }).installer, null);
  assert.equal(Object.hasOwn(options[0], "moduleBits"), false);
  const split = new Instance(main, {
    kernel,
    splitLoader: { manifest: { allBits: 3 } },
    installer({ inst }) { assert(inst instanceof Instance); return slot; },
  });
  assert.equal(split.installer, slot);
  assert.equal(options[1].moduleBits, 3);
  split.poison();
  assert.equal(split.installer, null);
});
