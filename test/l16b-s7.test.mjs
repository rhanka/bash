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
