import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { createAssetResolver } from "../../host/lazy/assets.js";
import { sriHash, validateEntry, verifyAsset } from "../../host/lazy/verify.js";
import { createPilotServer } from "../../tools/lazy/server.mjs";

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

const integrity = `sha256-${createHash("sha256").update(bytes).digest("base64")}`;

test("encode only a validated SHA-256 hex digest as SRI", () => {
  assert.equal(sriHash(jq.sha256), integrity);
  for (const invalid of [null, "", jq.sha256.toUpperCase(), jq.sha256 + "\n", "g".repeat(64)]) {
    assert.throws(() => sriHash(invalid), /sha256/);
  }
});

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
  const originalResponse = Object.defineProperty(response(), "url", { value: jq.url });
  const streaming = t.mock.method(WebAssembly, "compileStreaming");
  t.mock.method(crypto.subtle, "digest", () => assert.fail("Unexpected digest"));
  t.mock.method(globalThis, "fetch", function (req) {
    if (this !== globalThis) throw new TypeError("Illegal invocation");
    assert.ok(req instanceof Request);
    assert.equal(req.url, jq.url);
    assert.equal(req.integrity, integrity);
    assert.equal(req.mode, "cors");
    assert.equal(req.redirect, "error");
    assert.equal(req.credentials, "omit");
    return originalResponse;
  });
  const resolver = createAssetResolver([jq]);
  globalThis.fetch = () => assert.fail("fetch changed after construction");
  await resolver.prepare(1);
  assert.equal(streaming.mock.calls[0].arguments[0], originalResponse);
  assert.equal(streaming.mock.calls[0].arguments[0].url, jq.url);
});

test("a fetch wrapper that drops init options preserves Request integrity", async t => {
  const forward = t.mock.fn(() => response());
  t.mock.method(globalThis, "fetch", (input, options) => forward(input, { signal: options?.signal }));
  await createAssetResolver([jq]).prepare(1);
  assert.equal(forward.mock.callCount(), 1);
  const [req, options] = forward.mock.calls[0].arguments;
  assert.ok(req instanceof Request);
  assert.equal(req.integrity, integrity);
  assert.equal(Object.hasOwn(options, "integrity"), false);
});

test("native SRI compilation still checks decoded size and reflected interfaces", async t => {
  const fetch = t.mock.method(globalThis, "fetch", () => response());
  for (const [entry, error] of [
    [{ ...jq, byteLength: bytes.length + 1 }, /underflow/],
    [{ ...jq, byteLength: bytes.length - 1 }, /overflow/],
    [{ ...jq, imports: [] }, /imports mismatch/],
    [{ ...jq, exports: [] }, /exports mismatch/],
  ]) {
    await assert.rejects(createAssetResolver([entry]).prepare(1), error);
  }
  fetch.mock.mockImplementation(() => response(bytes, "application/octet-stream"));
  await createAssetResolver([jq]).prepare(1);
  await assert.rejects(createAssetResolver([{ ...jq, byteLength: 1 }]).prepare(1), /byteLength/);
});

test("an explicit fetch always uses Web Crypto even when SRI is supported", async t => {
  const digest = t.mock.method(crypto.subtle, "digest");
  const fetch = t.mock.method(globalThis, "fetch", (url, options) => {
    assert.equal(url, jq.url);
    assert.equal(Object.hasOwn(options, "integrity"), false);
    return response();
  });
  await createAssetResolver([jq], { fetch }).prepare(1);
  assert.equal(digest.mock.callCount(), 1);
});

test("Request implementations that ignore integrity use Web Crypto or refuse to load", async t => {
  const NativeRequest = Request;
  t.mock.method(globalThis, "Request", class extends NativeRequest {
    constructor(url) { super(url); }
  });
  const fetch = t.mock.method(globalThis, "fetch", (url, options) => {
    assert.equal(Object.hasOwn(options, "integrity"), false);
    const changed = bytes.slice();
    changed[changed.length - 3] = 104;
    return response(changed);
  });
  const digest = t.mock.method(crypto.subtle, "digest");
  await assert.rejects(createAssetResolver([jq]).prepare(1), /SHA-256 mismatch/);
  assert.equal(digest.mock.callCount(), 1);
  const savedCrypto = Object.getOwnPropertyDescriptor(globalThis, "crypto");
  Object.defineProperty(globalThis, "crypto", { configurable: true, value: {} });
  try {
    await assert.rejects(createAssetResolver([jq]).prepare(1), /Secure SHA-256 unavailable/);
    assert.equal(fetch.mock.callCount(), 1);
  } finally {
    Object.defineProperty(globalThis, "crypto", savedCrypto);
  }
});

test("the public verifier always rejects corrupted content regardless of extra options", async () => {
  const changed = bytes.slice();
  changed[changed.length - 3] = 104;
  await assert.rejects(verifyAsset(jq, changed, { sriVerified: true }), /SHA-256 mismatch/);
});

test("default fetch rejects corrupt, truncated, and valid replacement Wasm", async () => {
  const replaced = bytes.slice();
  replaced[replaced.length - 3] = 104;
  assert.ok(WebAssembly.validate(replaced));
  const server = await createPilotServer({ files: {
    "/good": { body: bytes },
    "/corrupt": { body: bytes, fault: "corrupt" },
    "/truncated": { body: bytes.subarray(0, -1) },
    "/replaced": { body: replaced },
  } });
  try {
    await createAssetResolver([{ ...jq, url: `${server.url}/good` }]).prepare(1);
    for (const kind of ["corrupt", "truncated", "replaced"]) {
      const entry = { ...jq, url: `${server.url}/${kind}` };
      await assert.rejects(createAssetResolver([entry]).prepare(1), { name: "TypeError", message: "fetch failed" });
    }
  } finally {
    await server.close();
  }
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

test("stream Wasm, fall back for other MIME or missing streaming support", async t => {
  const instantiate = t.mock.method(WebAssembly, "instantiateStreaming", () => assert.fail());
  const streaming = t.mock.method(WebAssembly, "compileStreaming");
  const compile = t.mock.method(WebAssembly, "compile");
  assert.ok(await verifyAsset(jq, response()) instanceof WebAssembly.Module);
  assert.equal(streaming.mock.callCount(), 1);
  assert.equal(compile.mock.callCount(), 0);
  await verifyAsset(jq, response(bytes, "application/octet-stream"));
  assert.equal(streaming.mock.callCount(), 1);
  try {
    WebAssembly.compileStreaming = undefined;
    await verifyAsset(jq, response());
  } finally {
    WebAssembly.compileStreaming = streaming;
  }
  assert.equal(compile.mock.callCount(), 2);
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

test("preserve falsy abort reasons on rejection and body cancellation", async () => {
  for (const reason of [null, false, 0, ""]) {
    const controller = new AbortController();
    controller.abort(reason);
    let cancelled;
    const body = new ReadableStream({ cancel(value) { cancelled = value; } });
    await assert.rejects(verifyAsset(jq, response(body), { signal: controller.signal }),
      error => error === reason);
    assert.equal(cancelled, reason);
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

test("SRI support does not waive the secure Web Crypto requirement", async t => {
  const fetch = t.mock.method(globalThis, "fetch", () => assert.fail("Unexpected fetch"));
  const savedCrypto = Object.getOwnPropertyDescriptor(globalThis, "crypto");
  Object.defineProperty(globalThis, "crypto", { configurable: true, value: {} });
  try {
    await assert.rejects(createAssetResolver([jq]).prepare(1), /Secure SHA-256 unavailable/);
    assert.equal(fetch.mock.callCount(), 0);
  } finally {
    Object.defineProperty(globalThis, "crypto", savedCrypto);
  }
  const savedContext = Object.getOwnPropertyDescriptor(globalThis, "isSecureContext");
  Object.defineProperty(globalThis, "isSecureContext", { configurable: true, value: false });
  try {
    await assert.rejects(createAssetResolver([jq]).prepare(1), /Secure SHA-256 unavailable/);
    assert.equal(fetch.mock.callCount(), 0);
  } finally {
    if (savedContext) Object.defineProperty(globalThis, "isSecureContext", savedContext);
    else delete globalThis.isSecureContext;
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
    for (const list of [[], ...changes.map(change => [{ ...descriptor, ...change }])]) {
      await assert.rejects(verifyAsset({ ...jq, [field]: list }, bytes), new RegExp(field));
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

test("early compilation failure stops the digest reader and upstream", async t => {
  let cancelled = false;
  t.mock.method(WebAssembly, "compileStreaming", async () => {
    throw new WebAssembly.CompileError("invalid code");
  });
  const body = new ReadableStream({ cancel() { cancelled = true; } });
  await assert.rejects(verifyAsset(jq, response(body)), /invalid code/);
  assert.ok(cancelled);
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
