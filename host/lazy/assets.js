import { validateEntry, verifyAsset } from "./verify.js";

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

export function createAssetResolver(manifest, {
  fetch: request = defaultFetch(), timeoutMs = 5_000,
} = {}) {
  if (!Array.isArray(manifest) || !manifest.length) throw new TypeError("Invalid asset manifest");
  if (typeof request !== "function") throw new TypeError("Invalid asset fetch");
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
      const response = await request(entry.url, {
        mode: "cors", redirect: "error", credentials: "omit", signal,
      });
      if (!(response instanceof Response)) throw new TypeError("Expected asset response");
      const module = await verifyAsset(entry, response, { signal });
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
