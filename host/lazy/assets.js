import { checkResponse, matchImportsExports, secureDigest, sriHash, validateEntry, verifyAsset } from "./verify.js";

// Return each prerequisite once, before its dependents. No network work during validation.
function closure(entries, id, ordered = new Set(), visiting = new Set()) {
  if (ordered.has(id)) return ordered;
  if (!entries.has(id)) throw new Error("Undeclared asset");
  if (visiting.has(id)) throw new Error("Cyclic asset dependencies");
  visiting.add(id);
  for (const dependency of entries.get(id).dependencies) closure(entries, dependency, ordered, visiting);
  visiting.delete(id);
  return ordered.add(id);
}

function defaultFetch() {
  const request = globalThis.fetch;
  return typeof request === "function" ? request.bind(globalThis) : undefined;
}

function integrityRequest(input, options, entry) {
  // Unsupported Request implementations use the mandatory Web Crypto verifier.
  if (globalThis.isSecureContext === false ||
      typeof Request !== "function" || !Request.prototype || !("integrity" in Request.prototype)) return;
  const integrity = sriHash(entry.sha256);
  try {
    const req = new Request(input, { ...options, integrity });
    if (req.integrity === integrity) return req;
  } catch {
    // A Request implementation may reject the integrity option.
  }
}

async function checkLength(reader, length, signal) {
  let remaining = length;
  for (;;) {
    const { done, value } = await reader.read();
    signal.throwIfAborted();
    if (done) break;
    remaining -= value.byteLength;
    if (remaining < 0) throw new Error("Asset overflow");
  }
  if (remaining !== 0) throw new Error("Asset underflow");
}

async function compileSriResponse(entry, response, signal) {
  checkResponse(response);
  try {
    signal.throwIfAborted();
    secureDigest();
    const mime = response.headers.get("Content-Type")?.toLowerCase();
    if (mime === "application/wasm" && typeof WebAssembly.compileStreaming === "function") {
      // Count decoded bytes independently while retaining the original URL for compilation.
      const reader = response.clone().body.getReader();
      try {
        const [module] = await Promise.all([
          WebAssembly.compileStreaming(response), checkLength(reader, entry.byteLength, signal),
        ]);
        return module;
      } finally {
        reader.cancel().catch(() => {});
      }
    }
    const bytes = await response.arrayBuffer();
    if (bytes.byteLength !== entry.byteLength) throw new Error("Invalid asset byteLength");
    signal.throwIfAborted();
    return WebAssembly.compile(bytes);
  } catch (error) {
    response.body.cancel(error).catch(() => {});
    throw error;
  }
}

export function createAssetResolver(manifest, {
  fetch, source, timeoutMs = 5_000,
} = {}) {
  if (!Array.isArray(manifest) || !manifest.length) throw new TypeError("Invalid asset manifest");
  const request = fetch === undefined ? defaultFetch() : fetch;
  if (typeof request !== "function" && (request !== undefined || source === undefined)) {
    throw new TypeError("Invalid asset fetch");
  }
  if (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0 || timeoutMs > 2_147_483_647) {
    throw new TypeError("Invalid asset timeout");
  }
  const entries = new Map();
  for (const value of manifest) {
    const entry = validateEntry(value);
    if (entries.has(entry.id)) throw new Error("Duplicate asset id");
    const first = entries.values().next().value;
    if (first && (entry.buildId !== first.buildId || entry.abiRevision !== first.abiRevision)) {
      throw new Error("Asset build or ABI mismatch");
    }
    entries.set(entry.id, entry);
  }
  const checked = new Set();
  for (const id of entries.keys()) closure(entries, id, checked);

  const modules = new Map();
  const flights = new Map();
  function start(id) {
    const entry = entries.get(id);
    const controller = new AbortController();
    const { signal } = controller;
    const flight = { controller, users: 0 };
    flights.set(id, flight);
    const timer = setTimeout(() => controller.abort(new DOMException("Asset timeout", "TimeoutError")), timeoutMs);
    function clear() {
      clearTimeout(timer);
      if (flights.get(id) === flight) flights.delete(id);
    }
    signal.addEventListener("abort", clear, { once: true });
    flight.promise = Promise.resolve().then(async () => {
      signal.throwIfAborted();
      const input = source === undefined ? entry.url : source(entry.url);
      let module;
      if (typeof input === "string") {
        if (!request) throw new TypeError("Invalid asset fetch");
        const options = { mode: "cors", redirect: "error", credentials: "omit", signal };
        secureDigest();
        // Relies on the captured global fetch enforcing Request.integrity (Fetch §4.1);
        // constructor echo checks do not prove fetch enforcement.
        const req = fetch === undefined ? integrityRequest(input, options, entry) : undefined;
        const response = await (req ? request(req) : request(input, options));
        if (!(response instanceof Response)) throw new TypeError("Expected asset response");
        module = req
          ? matchImportsExports(await compileSriResponse(entry, response, signal), entry)
          : await verifyAsset(entry, response, { signal });
      } else {
        module = await verifyAsset(entry, input, { signal });
      }
      signal.throwIfAborted();
      modules.set(id, module);
      return module;
    }).finally(clear);
    return flight;
  }

  // One caller may leave a shared flight without cancelling another caller's work.
  function acquire(id, signal) {
    if (modules.has(id)) return modules.get(id);
    const flight = flights.get(id) ?? start(id);
    const shared = flight.controller.signal;
    flight.users++;
    let abort;
    return new Promise((resolve, reject) => {
      abort = () => reject(signal?.aborted ? signal.reason : shared.reason);
      signal?.addEventListener("abort", abort, { once: true });
      shared.addEventListener("abort", abort, { once: true });
      flight.promise.then(resolve, reject);
    }).finally(() => {
      signal?.removeEventListener("abort", abort);
      shared.removeEventListener("abort", abort);
      if (--flight.users === 0 && flights.get(id) === flight) flight.controller.abort();
    });
  }

  async function prepare(id, { signal } = {}) {
    signal?.throwIfAborted();
    const ids = closure(entries, id);
    return Promise.all(Array.from(ids, key => acquire(key, signal)));
  }

  return Object.freeze({ prepare, entries: Object.freeze([...entries.values()]) });
}
