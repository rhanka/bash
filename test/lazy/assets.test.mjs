import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { createAssetResolver } from "../../host/lazy/assets.js";
import { validateEntry, verifyAsset } from "../../host/lazy/verify.js";

// (module (import "primary" "f" (func)) (export "g" (func 0)))
const bytes = Uint8Array.of(
  0, 97, 115, 109, 1, 0, 0, 0,
  1, 4, 1, 96, 0, 0,
  2, 13, 1, 7, 112, 114, 105, 109, 97, 114, 121, 1, 102, 0, 0,
  7, 5, 1, 1, 103, 0, 0,
);
const jq = {
  id: 1, url: "https://assets.example/jq.wasm", byteLength: bytes.length,
  sha256: createHash("sha256").update(bytes).digest("hex"), dependencies: [],
  abiRevision: 1, buildId: "build-1",
  imports: [{ module: "primary", name: "f", kind: "function" }],
  exports: [{ name: "g", kind: "function" }],
};
const yq = { ...jq, id: 2, url: "https://assets.example/yq.wasm", dependencies: [1] };
function response(body = bytes, mime = "application/wasm") {
  return new Response(body, { headers: { "Content-Type": mime, "Content-Length": "1" } });
}

test("manifest is closed, copied and frozen before use", async () => {
  const input = structuredClone(jq);
  const entry = validateEntry(input);
  for (const object of [entry, entry.imports, entry.imports[0], entry.exports, entry.dependencies]) {
    assert.ok(Object.isFrozen(object));
  }
  const resolver = createAssetResolver([input], { fetch(url, options) {
    assert.equal(url, jq.url);
    assert.equal(options.credentials, "omit");
    assert.equal(options.redirect, "error");
    assert.equal(options.mode, "cors");
    return response();
  } });
  input.url = "https://other.example/";
  input.imports[0].kind = "table";
  input.dependencies.push(4);
  assert.ok(Object.isFrozen(resolver));
  await assert.rejects(resolver.prepare("1"), /Undeclared/);
  await assert.rejects(resolver.prepare(4), /Undeclared/);
  await resolver.prepare(1);
});

test("validate plain, modified, and forged metadata before verification", async () => {
  const plain = structuredClone(jq);
  const validated = validateEntry(plain);
  plain.imports[0].kind = "invalid";
  await assert.rejects(verifyAsset(plain, bytes), /Invalid asset kind/);
  await assert.rejects(verifyAsset({ ...validated, id: -1 }, bytes), /Invalid asset id/);
  await assert.rejects(verifyAsset(Object.freeze({ ...validated, extra: true }), bytes), /Invalid asset fields/);
  assert.ok(await verifyAsset(validated, bytes) instanceof WebAssembly.Module);
});

test("reject invalid metadata and inconsistent dependency graphs at construction", () => {
  for (const change of [
    { id: -1 }, { id: "1" }, { url: "/relative" }, { url: "https://user@assets.example/" },
    { url: "file:///asset" }, { byteLength: 0.5 }, { sha256: jq.sha256.toUpperCase() },
    { sha256: "0" }, { dependencies: [1] }, { dependencies: [3] }, { dependencies: null },
    { abiRevision: -1 }, { buildId: "" }, { imports: [{}] }, { exports: [{ name: "g", kind: "bad" }] },
    { credentials: "include" }, { imports: [...jq.imports, ...jq.imports] },
  ]) assert.throws(() => createAssetResolver([{ ...jq, ...change }]));
  for (const other of [jq, { ...yq, buildId: "different" }, { ...yq, abiRevision: 2 }]) {
    assert.throws(() => createAssetResolver([jq, other]));
  }
  assert.throws(() => createAssetResolver([{ ...jq, dependencies: [2] }, yq]), /Cyclic/);
});

test("capture the default fetch with its global receiver at construction", async t => {
  t.mock.method(globalThis, "fetch", function (url) {
    if (this !== globalThis) throw new TypeError("Illegal invocation");
    assert.equal(url, jq.url);
    return response();
  });
  const resolver = createAssetResolver([jq]);
  globalThis.fetch = () => assert.fail("fetch changed after construction");
  await resolver.prepare(1);
});

test("reject invalid fetch and timeout options at construction", () => {
  for (const fetch of [null, false, {}, "fetch"]) {
    assert.throws(() => createAssetResolver([jq], { fetch }), /Invalid asset fetch/);
  }
  for (const timeoutMs of [0, -1, NaN, Infinity, "1", null, 0.5, 2_147_483_648]) {
    assert.throws(() => createAssetResolver([jq], { timeoutMs }), /Invalid asset timeout/);
  }
  const saved = globalThis.fetch;
  try {
    globalThis.fetch = undefined;
    assert.throws(() => createAssetResolver([jq]), /Invalid asset fetch/);
    assert.doesNotThrow(() => createAssetResolver([jq], { fetch: saved }));
  } finally {
    globalThis.fetch = saved;
  }
});

test("compile and digest the same bytes in parallel for both MIME types and raw input", async t => {
  const instantiate = t.mock.method(WebAssembly, "instantiateStreaming", () => assert.fail());
  const streaming = t.mock.method(WebAssembly, "compileStreaming", () => assert.fail());
  const subtle = globalThis.crypto.subtle;
  const digestBytes = subtle.digest.bind(subtle);
  const digest = t.mock.method(subtle, "digest", (algorithm, input) => {
    assert.equal(algorithm, "SHA-256");
    assert.equal(input, compile.mock.calls.at(-1).arguments[0]);
    return digestBytes(algorithm, input);
  });
  const compileBytes = WebAssembly.compile;
  const compile = t.mock.method(WebAssembly, "compile", async input => {
    await Promise.resolve();
    assert.equal(digest.mock.callCount(), compile.mock.callCount());
    return compileBytes(input);
  });
  for (const source of [response(), response(bytes, "application/octet-stream"), bytes]) {
    assert.ok(await verifyAsset(jq, source) instanceof WebAssembly.Module);
  }
  assert.equal(compile.mock.callCount(), 3);
  assert.equal(digest.mock.callCount(), 3);
  assert.equal(streaming.mock.callCount(), 0);
  assert.equal(instantiate.mock.callCount(), 0);
});

for (const mime of ["application/wasm", "text/plain"]) {
  test(`skip empty chunks through EOF with ${mime}`, async () => {
    const body = new ReadableStream({
      start(controller) {
        controller.enqueue(new Uint8Array(0));
        controller.enqueue(bytes.subarray(0, 8));
        controller.enqueue(new Uint8Array(0));
        controller.enqueue(bytes.subarray(8));
        controller.enqueue(new Uint8Array(0));
        controller.close();
      },
    });
    const module = await verifyAsset(jq, response(body, mime), { signal: AbortSignal.timeout(2_000) });
    assert.ok(module instanceof WebAssembly.Module);
  });

  test(`require EOF and cancel on excess decoded bytes with ${mime}`, async () => {
    let cancelled = false;
    const body = new ReadableStream({
      start(controller) {
        controller.enqueue(bytes);
        controller.enqueue(Uint8Array.of(1));
      },
      cancel() { cancelled = true; },
    });
    await assert.rejects(verifyAsset(jq, response(body, mime)), /overflow/);
    assert.ok(cancelled);
    await assert.rejects(verifyAsset(jq, response(bytes.slice(1), mime)), /underflow/);
  });
}

test("discard a valid compilation with the wrong digest and retry", async () => {
  const changed = bytes.slice();
  changed[changed.length - 3] = 104;
  let calls = 0;
  const resolver = createAssetResolver([jq], { fetch: () => response(++calls === 1 ? changed : bytes) });
  await assert.rejects(resolver.prepare(1), /SHA-256 mismatch/);
  await resolver.prepare(1);
  assert.equal(calls, 2);
});

test("preserve falsy abort reasons before and during a stalled read", async () => {
  for (const preAborted of [true, false]) {
    for (const reason of [null, false, 0, ""]) {
      const controller = new AbortController();
      if (preAborted) controller.abort(reason);
      let cancelled;
      const body = new ReadableStream({ cancel(value) { cancelled = value; } });
      const result = verifyAsset(jq, response(body), { signal: controller.signal });
      if (!preAborted) controller.abort(reason);
      await assert.rejects(result, error => error === reason);
      assert.equal(cancelled, reason);
      assert.equal(body.locked, false);
    }
  }
});

test("missing digest or insecure context fails closed", async () => {
  for (const [key, value] of [["crypto", {}], ["crypto", { subtle: {} }], ["isSecureContext", false]]) {
    const saved = Object.getOwnPropertyDescriptor(globalThis, key);
    try {
      Object.defineProperty(globalThis, key, { configurable: true, value });
      await assert.rejects(verifyAsset(jq, response()), /SHA-256 unavailable/);
    } finally {
      if (saved) Object.defineProperty(globalThis, key, saved);
      else delete globalThis[key];
    }
  }
});

test("reject opaque, failed and redirected responses", async () => {
  for (const res of [new Response(bytes, { status: 404 }),
    Object.defineProperty(response(), "type", { value: "opaque" }),
    Object.defineProperty(response(), "redirected", { value: true })]) {
    await assert.rejects(createAssetResolver([jq], { fetch: () => res }).prepare(1), /response/);
  }
});

test("check exact reflected interfaces", async () => {
  for (const field of ["imports", "exports"]) {
    const descriptor = jq[field][0];
    const changes = [{ name: "other" }, { kind: "memory" }];
    if (field === "imports") changes.push({ module: "other" });
    const extra = { ...descriptor, name: "extra" };
    for (const list of [[], [descriptor, extra], ...changes.map(change => [{ ...descriptor, ...change }])]) {
      await assert.rejects(verifyAsset({ ...jq, [field]: list }, bytes), new RegExp(`Asset ${field} mismatch`));
    }
  }
});

test("copy caller buffers and respect view boundaries before awaiting digest", async () => {
  const padded = new Uint8Array(bytes.length + 2);
  padded.set(bytes, 1);
  for (const source of [bytes.slice().buffer, new DataView(padded.buffer, 1, bytes.length)]) {
    const result = verifyAsset(jq, source);
    new Uint8Array(source.buffer ?? source).fill(0);
    assert.ok(await result instanceof WebAssembly.Module);
  }
});

test("share failed flights, retry, and cache only within this resolver", async () => {
  let calls = 0;
  function fetch() {
    if (++calls === 1) throw new Error("offline");
    return response();
  }
  const resolver = createAssetResolver([jq], { fetch });
  await Promise.all([1, 1].map(id => assert.rejects(resolver.prepare(id), /offline/)));
  assert.equal(calls, 1);
  const [module] = await resolver.prepare(1);
  assert.equal((await resolver.prepare(1))[0], module);
  assert.equal(calls, 2);
  await createAssetResolver([jq], { fetch }).prepare(1);
  assert.equal(calls, 3);
});

test("start jq and yq together and wait for both in dependency order", async () => {
  const pending = new Map();
  const resolver = createAssetResolver([yq, jq], {
    fetch: url => new Promise(resolve => pending.set(url, resolve)),
  });
  let ready = false;
  const result = resolver.prepare(2).then(value => { ready = true; return value; });
  await Promise.resolve();
  assert.deepEqual([...pending.keys()], [jq.url, yq.url]);
  pending.get(yq.url)(response());
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(ready, false);
  const shared = resolver.prepare(1);
  pending.get(jq.url)(response());
  const modules = await result;
  assert.equal(modules.length, 2);
  assert.equal(modules[0], (await shared)[0]);
  assert.notEqual(modules[0], modules[1]);
});

test("one caller can leave a shared flight", async () => {
  const controller = new AbortController();
  let calls = 0;
  const resolver = createAssetResolver([jq], { fetch() { calls++; return response(); } });
  const first = resolver.prepare(1, { signal: controller.signal });
  const second = resolver.prepare(1);
  controller.abort();
  await assert.rejects(first, { name: "AbortError" });
  await second;
  assert.equal(calls, 1);
});

test("abort the shared fetch and cancel its body only after both callers leave", async () => {
  let upstream;
  let cancellations = 0;
  const resolver = createAssetResolver([jq], { fetch(url, { signal }) {
    assert.equal(upstream, undefined);
    upstream = signal;
    return response(new ReadableStream({ cancel() { cancellations++; } }));
  } });
  const a = new AbortController();
  const b = new AbortController();
  const first = resolver.prepare(1, { signal: a.signal });
  const second = resolver.prepare(1, { signal: b.signal });
  await new Promise(resolve => setImmediate(resolve));
  a.abort();
  await assert.rejects(first, { name: "AbortError" });
  assert.equal(upstream.aborted, false);
  assert.equal(cancellations, 0);
  b.abort();
  await assert.rejects(second, { name: "AbortError" });
  assert.equal(upstream.aborted, true);
  assert.equal(cancellations, 1);
});

for (const timeout of [false, true]) {
  test(`${timeout ? "timeout" : "caller abort"} cancels a stalled stream and permits retry`, async () => {
    const controller = new AbortController();
    let cancelled = false;
    let signal;
    const resolver = createAssetResolver([jq], {
      timeoutMs: timeout ? 50 : 5_000,
      fetch(url, options) {
        if (signal) return response();
        signal = options.signal;
        return response(new ReadableStream({ cancel() { cancelled = true; } }));
      },
    });
    const result = resolver.prepare(1, { signal: controller.signal });
    if (!timeout) setImmediate(() => controller.abort());
    await assert.rejects(result, { name: timeout ? "TimeoutError" : "AbortError" });
    assert.ok(signal.aborted);
    assert.ok(cancelled);
    await resolver.prepare(1);
  });
}

test("start the digest even when compilation fails", async t => {
  const digest = t.mock.method(globalThis.crypto.subtle, "digest");
  t.mock.method(WebAssembly, "compile", async () => {
    throw new WebAssembly.CompileError("invalid code");
  });
  await assert.rejects(verifyAsset(jq, response()), /invalid code/);
  assert.equal(digest.mock.callCount(), 1);
});

test("a pending SHA-256 mismatch takes priority over a compilation rejection", async t => {
  const digest = Promise.withResolvers();
  t.mock.method(globalThis.crypto.subtle, "digest", () => digest.promise);
  const compile = t.mock.method(WebAssembly, "compile", async () => {
    throw new WebAssembly.CompileError("invalid code");
  });
  const result = assert.rejects(verifyAsset(jq, bytes), /SHA-256 mismatch/);
  await assert.rejects(compile.mock.calls[0].result, /invalid code/);
  digest.resolve(new ArrayBuffer(32));
  await result;
});

test("reject non-byte chunks and cancel the upstream reader", async () => {
  let cancelled;
  const body = new ReadableStream({
    start(controller) { controller.enqueue("invalid chunk"); },
    cancel(reason) { cancelled = reason; },
  });
  await assert.rejects(verifyAsset(jq, response(body)), error => {
    assert.equal(error, cancelled);
    assert.ok(error instanceof TypeError);
    assert.equal(error.message, "Expected asset bytes");
    return true;
  });
  assert.equal(body.locked, false);
});

test("a late response cannot replace a successful retry after timeout", async () => {
  let deliver;
  let cancelled = false;
  const resolver = createAssetResolver([jq], {
    timeoutMs: 100,
    fetch: () => deliver ? response() : new Promise(resolve => { deliver = resolve; }),
  });
  await assert.rejects(resolver.prepare(1), { name: "TimeoutError" });
  const [module] = await resolver.prepare(1);
  deliver(response(new ReadableStream({ cancel() { cancelled = true; } })));
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(cancelled);
  assert.equal((await resolver.prepare(1))[0], module);
});

test("a failed dependency prevents readiness and can be retried independently", async () => {
  let calls = 0;
  const resolver = createAssetResolver([jq, yq], {
    fetch(url) {
      if (url === jq.url && ++calls === 1) return response(new Uint8Array(bytes.length));
      return response();
    },
  });
  await assert.rejects(resolver.prepare(2));
  assert.equal((await resolver.prepare(2)).length, 2);
  assert.equal(calls, 2);
});
