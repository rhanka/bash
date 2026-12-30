// Only the trusted entry supplies metadata. Snapshot every level before any async work.
function check(condition, field) {
  if (!condition) throw new TypeError(`Invalid asset ${field}`);
}

function record(value, keys) {
  check(value && [Object.prototype, null].includes(Object.getPrototypeOf(value)), "record");
  check(Reflect.ownKeys(value).length === keys.length, "fields");
  const copy = {};
  for (const key of keys) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    check(descriptor && Object.hasOwn(descriptor, "value"), "fields");
    copy[key] = descriptor.value;
  }
  return Object.freeze(copy);
}

function list(value, copy) {
  check(Array.isArray(value), "list");
  return Object.freeze(Array.from(value, copy));
}

function assetId(id) {
  check(Number.isSafeInteger(id) && id >= 0, "id");
  return id;
}

function checkHash(hex) {
  check(typeof hex === "string" && /^[a-f0-9]{64}$/.test(hex), "sha256");
}

export function sriHash(hex) {
  checkHash(hex);
  return `sha256-${btoa(String.fromCharCode(...hex.match(/../g).map(pair => parseInt(pair, 16))))}`;
}

function descriptors(values, imported) {
  const names = new Set();
  return list(values, value => {
    const item = record(value, imported ? ["module", "name", "kind"] : ["name", "kind"]);
    check(!imported || typeof item.module === "string" && item.module.length, "import module");
    check(typeof item.name === "string" && item.name.length, "name");
    check(["function", "memory", "table", "global", "tag"].includes(item.kind), "kind");
    const key = JSON.stringify([item.module, item.name]);
    check(!names.has(key), "duplicate descriptor");
    names.add(key);
    return item;
  });
}

export function validateEntry(value) {
  const entry = record(value, [
    "id", "url", "byteLength", "sha256", "dependencies", "abiRevision", "buildId", "imports", "exports",
  ]);
  assetId(entry.id);
  check(typeof entry.url === "string" && !/[\s\\]/.test(entry.url) && /^https?:\/\//.test(entry.url), "url");
  const url = new URL(entry.url);
  check(!url.username && !url.password && !url.hash, "url");
  check(Number.isSafeInteger(entry.byteLength) && entry.byteLength > 0, "byteLength");
  checkHash(entry.sha256);
  check(Number.isSafeInteger(entry.abiRevision) && entry.abiRevision >= 0, "abiRevision");
  check(typeof entry.buildId === "string" && entry.buildId.trim().length, "buildId");
  const dependencies = list(entry.dependencies, assetId);
  check(!dependencies.includes(entry.id) && new Set(dependencies).size === dependencies.length, "dependencies");
  return Object.freeze({
    ...entry, dependencies, imports: descriptors(entry.imports, true), exports: descriptors(entry.exports, false),
  });
}

function cancel(stream, error) {
  stream?.cancel(error).catch(() => {});
}

// Fetch §4.1 applies SRI to the decoded body, including cached, compressed,
// and service worker responses, before exposing it to the loader.
export function checkResponse(response) {
  if (!response.ok || response.type === "opaque" || response.redirected || !response.body) {
    const error = new Error("Invalid asset response");
    cancel(response.body, error);
    throw error;
  }
}

export function secureDigest() {
  const subtle = globalThis.crypto?.subtle;
  if (globalThis.isSecureContext === false || typeof subtle?.digest !== "function") {
    throw new Error("Secure SHA-256 unavailable");
  }
  return subtle;
}

// Keep ownership of the upstream reader even when both tee branches are locked.
function bounded(body, length, signal) {
  const reader = body.getReader();
  let controller;
  let count = 0;
  function stop(error) {
    controller.error(error);
    cancel(reader, error);
  }
  const abort = () => stop(signal.reason);
  const stream = new ReadableStream({
    start(target) { controller = target; },
    async pull(target) {
      try {
        for (;;) {
          const { done, value } = await reader.read();
          signal?.throwIfAborted();
          if (done) {
            if (count !== length) throw new Error("Asset underflow");
            target.close();
            return;
          }
          if (!(value instanceof Uint8Array)) throw new TypeError("Expected asset bytes");
          if (!value.byteLength) continue;
          count += value.byteLength;
          if (count > length) throw new Error("Asset overflow");
          target.enqueue(new Uint8Array(value));
          return;
        }
      } catch (error) {
        stop(error);
      }
    },
    cancel(error) { cancel(reader, error); },
  });
  signal?.addEventListener("abort", abort, { once: true });
  return { stream, stop, dispose: () => signal?.removeEventListener("abort", abort) };
}

async function collect(stream, length) {
  const bytes = new Uint8Array(length);
  const reader = stream.getReader();
  let offset = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return bytes;
    bytes.set(value, offset);
    offset += value.length;
  }
}

async function authenticate(bytes, entry, subtle) {
  const digest = new Uint8Array(await subtle.digest("SHA-256", bytes));
  const hex = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
  if (hex !== entry.sha256) throw new Error("Asset SHA-256 mismatch");
  return bytes;
}

function match(actual, expected, field) {
  if (actual.length !== expected.length || !expected.every(item =>
    actual.some(other => item.module === other.module && item.name === other.name && item.kind === other.kind))) {
    throw new Error(`Asset ${field} mismatch`);
  }
}

export function matchImportsExports(module, entry) {
  match(WebAssembly.Module.imports(module), entry.imports, "imports");
  match(WebAssembly.Module.exports(module), entry.exports, "exports");
  return module;
}

export async function verifyAsset(metadata, source, { signal } = {}) {
  const entry = validateEntry(metadata);
  const response = source instanceof Response;
  if (response) checkResponse(source);
  let subtle;
  try {
    signal?.throwIfAborted();
    subtle = secureDigest();
  } catch (error) {
    if (response) cancel(source.body, error);
    throw error;
  }

  let module;
  if (response) {
    const input = bounded(source.body, entry.byteLength, signal);
    try {
      const mime = source.headers.get("Content-Type")?.toLowerCase();
      if (mime === "application/wasm" && typeof WebAssembly.compileStreaming === "function") {
        const [code, data] = input.stream.tee();
        const compilation = WebAssembly.compileStreaming(new Response(code, { headers: { "Content-Type": mime } }));
        const integrity = collect(data, entry.byteLength).then(bytes => authenticate(bytes, entry, subtle));
        [module] = await Promise.all([compilation, integrity]);
      } else {
        const bytes = await collect(input.stream, entry.byteLength);
        await authenticate(bytes, entry, subtle);
        signal?.throwIfAborted();
        module = await WebAssembly.compile(bytes);
      }
    } catch (error) {
      input.stop(error);
      throw error;
    } finally {
      input.dispose();
    }
  } else {
    check(source instanceof ArrayBuffer || ArrayBuffer.isView(source), "source");
    check(source.byteLength === entry.byteLength, "byteLength");
    const view = ArrayBuffer.isView(source)
      ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength) : new Uint8Array(source);
    const bytes = await authenticate(new Uint8Array(view), entry, subtle);
    signal?.throwIfAborted();
    module = await WebAssembly.compile(bytes);
  }
  signal?.throwIfAborted();
  return matchImportsExports(module, entry);
}
