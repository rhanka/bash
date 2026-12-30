// Only the trusted entry supplies metadata. Snapshot every level before any async work.
const validatedEntries = new WeakSet();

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
  check(typeof entry.sha256 === "string" && /^[a-f0-9]{64}$/.test(entry.sha256), "sha256");
  check(Number.isSafeInteger(entry.abiRevision) && entry.abiRevision >= 0, "abiRevision");
  check(typeof entry.buildId === "string" && entry.buildId.trim().length, "buildId");
  const dependencies = list(entry.dependencies, assetId);
  check(!dependencies.includes(entry.id) && new Set(dependencies).size === dependencies.length, "dependencies");
  const validated = Object.freeze({
    ...entry, dependencies, imports: descriptors(entry.imports, true), exports: descriptors(entry.exports, false),
  });
  validatedEntries.add(validated);
  return validated;
}

function cancel(stream, error) {
  stream?.cancel(error).catch(() => {});
}

function checkResponse(response) {
  if (!response.ok || response.type === "opaque" || response.redirected || !response.body) {
    const error = new Error("Invalid asset response");
    cancel(response.body, error);
    throw error;
  }
}

async function readBounded(body, length, signal) {
  const reader = body.getReader();
  const abort = () => cancel(reader, signal.reason);
  signal?.addEventListener("abort", abort, { once: true });
  try {
    const bytes = new Uint8Array(length);
    let offset = 0;
    for (;;) {
      const { done, value } = await reader.read();
      signal?.throwIfAborted();
      if (done) {
        if (offset !== length) throw new Error("Asset underflow");
        return bytes;
      }
      if (!(value instanceof Uint8Array)) throw new TypeError("Expected asset bytes");
      if (!value.byteLength) continue;
      if (offset + value.byteLength > length) throw new Error("Asset overflow");
      bytes.set(value, offset);
      offset += value.byteLength;
    }
  } catch (error) {
    cancel(reader, error);
    signal?.throwIfAborted();
    throw error;
  } finally {
    signal?.removeEventListener("abort", abort);
    reader.releaseLock();
  }
}

async function authenticate(bytes, entry, subtle) {
  const digest = new Uint8Array(await subtle.digest("SHA-256", bytes));
  const hex = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
  if (hex !== entry.sha256) throw new Error("Asset SHA-256 mismatch");
}

function match(actual, expected, field) {
  const key = item => JSON.stringify([item.module, item.name, item.kind]);
  const remaining = new Set(actual.map(key));
  if (actual.length !== expected.length || !expected.every(item => remaining.delete(key(item)))) {
    throw new Error(`Asset ${field} mismatch`);
  }
}

export async function verifyAsset(metadata, source, { signal } = {}) {
  const entry = validatedEntries.has(metadata) ? metadata : validateEntry(metadata);
  const subtle = globalThis.crypto?.subtle;
  const response = source instanceof Response;
  if (response) checkResponse(source);
  if (globalThis.isSecureContext === false || typeof subtle?.digest !== "function" || signal?.aborted) {
    const error = signal?.aborted ? signal.reason : new Error("Secure SHA-256 unavailable");
    if (response) cancel(source.body, error);
    throw error;
  }

  let bytes;
  if (response) {
    bytes = await readBounded(source.body, entry.byteLength, signal);
    signal?.throwIfAborted();
  } else {
    check(source instanceof ArrayBuffer || ArrayBuffer.isView(source), "source");
    check(source.byteLength === entry.byteLength, "byteLength");
    const view = ArrayBuffer.isView(source)
      ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength) : new Uint8Array(source);
    bytes = new Uint8Array(view);
  }
  const compilation = WebAssembly.compile(bytes);
  const integrity = authenticate(bytes, entry, subtle);
  const [module] = await Promise.all([compilation.catch(async error => {
    // Report an integrity mismatch first when the same bytes also fail to compile.
    await integrity;
    throw error;
  }), integrity]);
  signal?.throwIfAborted();
  match(WebAssembly.Module.imports(module), entry.imports, "imports");
  match(WebAssembly.Module.exports(module), entry.exports, "exports");
  return module;
}
