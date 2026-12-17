import test from "node:test";
import assert from "node:assert/strict";
import { CHUNK, execLoop, runAsync, runSync } from "../host/core/driver.js";
import { Instance } from "../host/core/instance.js";
import { profileLimits } from "../host/core/limits.js";
import { enc, internal, module } from "./kt.mjs";

const url = "https://example.invalid/echo";
const header = { name: "x", value: Uint8Array.of(0xff, 0) };
const head = { url, status: 200, statusText: "OK", headers: [header] };
const hop = { ...head, url: "https://example.invalid/start", status: 303, statusText: "See Other" };
const reply = (body = enc("ok")) => ({ ...head, redirectChain: [hop], body });
const options = (signal) => ({ env: [], args: [], stdin: enc("unrelated"), signal });
const state = (inst, fetchHandler) => ({
  holder: { attachNow: () => inst }, limits: profileLimits("contain"), headroom: 32 << 20, fetchHandler,
});

function kernel(network, handler) {
  const inst = new Instance(module, internal());
  const { engine } = inst;
  engine.configure(256n << 20n);
  const root = engine.Vfs.create(1_000_000n);
  const shell = engine.Shell.create(root, {
    limits: { profile: "contain", overrides: [] }, grants: { network }, customCommands: [],
    env: [], defaultLayout: false, trace: false, coverage: false,
  });
  const B = { ...state(inst, handler), shell };
  return (script = "__fetch " + url, signal) => runAsync(execLoop(B, script, options(signal)));
}

test("the test component denies missing grants at both boundaries", async (t) => {
  const ambient = t.mock.method(globalThis, "fetch", () => assert.fail("ambient fetch"));
  let n = 0;
  const denied = await kernel(false, () => { n++; })();
  assert.equal(denied.exitCode, 126);
  assert.equal(n, 0);
  const absent = await kernel(true, undefined)();
  assert.equal(absent.stderr, "fetch: access-denied\n");
  assert.equal(ambient.mock.callCount(), 0);
});

test("the WIT probe preserves stdin, permits re-entry and isolates subsequent replies", async () => {
  const seen = [];
  const run = kernel(true, async (req, signal) => {
    seen.push([req, signal]);
    if (seen.length === 2) throw { code: "timeout", detail: enc("late") };
    assert.equal((await run("echo nested")).stdout, "nested\n");
    return reply();
  });
  const r = await run(`__fetch ${url}\n__fetch ${url}\n__stdin`);
  assert.equal(r.stdout, "200\nokunrelated");
  assert.equal(r.stderr, "fetch: timeout\n");
  assert.equal(seen.length, 2);
  assert.deepEqual(seen[0][0], {
    method: "GET", url, headers: [], body: new Uint8Array(), inputLen: 0n,
    followRedirects: true, maxRedirects: undefined, timeoutMs: 30000, maxResponseBytes: 10n << 20n,
  });
  assert.ok(seen.every(([, signal]) => signal.aborted));
});

// A producer double exercises requests not issued by __fetch before S9 registers curl.
function exchange(handler, upload = new Uint8Array(), signal) {
  const val = { method: "PATCH", url, headers: [header, header], inputLen: BigInt(upload.length),
    followRedirects: false, maxRedirects: 1, timeoutMs: 21, maxResponseBytes: BigInt(CHUNK + 1) };
  const pushes = [], resumes = [], reads = [];
  const empty = () => new Uint8Array();
  let pos = 0;
  const done = { status: "completed", exitCode: 0, env: [] };
  const fiber = {
    takeStdout: empty, takeStderr: empty, writeStdin() {}, [Symbol.dispose]() {},
    run: () => ({ tag: "host-call", val: { epoch: 42n, req: { tag: "fetch", val } } }),
    readCallInput(epoch, fd, size) {
      reads.push([epoch, fd, size]);
      const bytes = upload.slice(pos, pos + size);
      pos += bytes.length;
      return bytes;
    },
    pushCallData(...args) { pushes.push(args); },
    resume(epoch, outcome) {
      resumes.push([epoch, outcome]);
      return { tag: "done", val: done };
    },
    cancel: (status) => ({ ...done, status, exitCode: 124 }),
  };
  const inst = { engine: { Fiber: { spawn: () => fiber } }, call: (fn) => fn(), check() {}, onPoison() {} };
  const B = state(inst, handler);
  const loop = execLoop(B, "", options(signal));
  return { B, val, reads, pushes, resumes, loop, run: () => runAsync(loop) };
}

test("binary transfers use fd 0 and Body in at most 1 MiB chunks and resume once", async () => {
  const data = new Uint8Array(CHUNK + 1);
  data[CHUNK] = 255;
  let request;
  const x = exchange(async (req) => { request = req; return reply(data); }, data);
  await x.run();
  assert.deepEqual(request, { ...x.val, body: data });
  assert.deepEqual(x.reads, [[42n, 0, CHUNK], [42n, 0, 1]]);
  assert.deepEqual(x.pushes, [[42n, "body", data.slice(0, CHUNK)], [42n, "body", data.slice(CHUNK)]]);
  assert.deepEqual(x.resumes, [[42n, { tag: "fetched", val: { ...head, redirectChain: [hop] } }]]);
});

test("headroom accounts for all heads, UTF-8 fields, byte values and list strides", async () => {
  const wire = reply();
  wire.statusText = "é";
  const size = (h) => enc(h.url + h.statusText).length + 16 + 1 + 2;
  const total = size(wire) + 28 + size(hop);
  for (const left of [total, total - 1]) {
    const x = exchange(async () => wire);
    x.B.headroom = 2 * left;
    await x.run();
    const ok = left === total;
    assert.equal(x.resumes[0][1].tag, ok ? "fetched" : "limit-exceeded");
    assert.equal(x.pushes.length, Number(ok));
    if (!ok) assert.equal(x.resumes[0][1].val, "headroom");
  }
  for (const detail of [new Uint8Array(4), new Uint8Array(5)]) {
    const x = exchange(async () => { throw { code: "redirect-denied", detail }; });
    x.B.limits.maxStringLength = 4;
    await x.run();
    assert.deepEqual(x.resumes[0][1], detail.length === 4
      ? { tag: "net-failed", val: { code: "redirect-denied", detail } }
      : { tag: "limit-exceeded", val: "maxStringLength" });
  }
  const x = exchange(() => ({ ...reply(), redirectChain: [{ ...hop, headers: [{ ...header, value: new Uint8Array(51) }] }] }));
  x.B.limits.maxStringLength = 50;
  await x.run();
  assert.deepEqual(x.resumes[0][1], { tag: "limit-exceeded", val: "maxStringLength" });
  assert.equal(x.pushes.length, 0);
});

test("size failures and transport exceptions expose no partial body or private text", async () => {
  for (const [handler, code, message] of [
    [() => reply(new Uint8Array(CHUNK + 2)), "response-too-large", ""],
    [() => { throw Error("X-Private: secret"); }, "network", "fetch failed"],
  ]) {
    const x = exchange(handler);
    await x.run();
    assert.deepEqual(x.resumes, [[42n, { tag: "net-failed", val: { code, detail: enc(message) } }]]);
    assert.deepEqual(x.pushes, []);
  }
});

test("abort detaches the handler and a late response cannot write or resume", async () => {
  const controller = new AbortController();
  const pending = Promise.withResolvers();
  let signal;
  const x = exchange((_, s) => {
    signal = s;
    controller.abort();
    return pending.promise;
  }, undefined, controller.signal);
  x.B.limits.maxExtensionCleanupTimeMs = 1;
  assert.equal((await x.run()).exitCode, 124);
  assert.equal(signal.aborted, true);
  pending.resolve(reply());
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual([x.pushes, x.resumes], [[], []]);
});

test("missing upload, inherited handler and synchronous execution fail before dispatch", async () => {
  let calls = 0;
  const handler = () => { calls++; return reply(); };
  const missing = exchange(handler);
  missing.val.inputLen = 1n;
  await missing.run();
  assert.equal(missing.resumes[0][1].tag, "denied");
  const inherited = exchange(handler);
  delete inherited.B.fetchHandler;
  Object.setPrototypeOf(inherited.B, { fetchHandler: handler });
  await inherited.run();
  assert.equal(inherited.resumes[0][1].tag, "denied");
  assert.throws(() => runSync(exchange(handler).loop), { name: "AsyncCapabilityError" });
  assert.equal(calls, 0);
});
