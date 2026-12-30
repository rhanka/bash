import { KernelPoisonedError } from "./errors.js";
import { now } from "./clock.js";
import { raceExec } from "./race.js";

const ASSET_TIMEOUT_MS = 5_000;
const OK = Object.freeze({ ok: true });
const failure = (kind) => ({ ok: false, kind });
const importKey = ({ module, name, kind }) => JSON.stringify([module, name, kind]);
const exportKinds = {
  function: (value) => typeof value === "function",
  global: (value) => value instanceof WebAssembly.Global,
  memory: (value) => value instanceof WebAssembly.Memory,
  table: (value) => value instanceof WebAssembly.Table,
};

function requireMetadata(valid) {
  if (!valid) throw new TypeError("Invalid module installer manifest");
}

function validateManifest(manifest) {
  const { groups, allBits } = manifest ?? {};
  requireMetadata(Array.isArray(groups) && groups.length > 0 && groups.length <= 32 &&
    allBits === 2 ** groups.length - 1);
  const entries = new Map();
  const assets = new Set();
  for (const [index, entry] of groups.entries()) {
    requireMetadata(entry && typeof entry === "object");
    // Asset metadata uses non-negative safe integers, independently of group names.
    const { id, assetId, mask, dependsOn, imports, slots } = entry;
    requireMetadata(typeof id === "string" && id.length && !entries.has(id) && !assets.has(assetId) &&
      Number.isSafeInteger(assetId) && assetId >= 0 &&
      Array.isArray(dependsOn) && new Set(dependsOn).size === dependsOn.length && Array.isArray(imports));
    const allowed = new Set();
    const tables = new Set();
    let memories = 0;
    for (const item of imports) {
      requireMetadata(item?.module === "primary" && typeof item.name === "string" && item.name.length &&
        Object.hasOwn(exportKinds, item.kind) && !allowed.has(importKey(item)));
      allowed.add(importKey(item));
      if (item.kind === "table") tables.add(item.name);
      if (item.kind === "memory") memories++;
    }
    requireMetadata(memories <= 1 && (slots === undefined || Array.isArray(slots)));
    const ranges = slots && Array.from(slots, (slot) => {
      requireMetadata(slot && tables.has(slot.table) && Number.isSafeInteger(slot.start) && slot.start >= 0 &&
        Number.isSafeInteger(slot.count) && slot.count > 0 && slot.start + slot.count <= 2 ** 32);
      return { table: slot.table, start: slot.start, end: slot.start + slot.count };
    }).sort((a, b) => a.start - b.start);
    requireMetadata(!ranges || ranges.every((range, i) => !i ||
      (range.table === ranges[0].table && range.start >= ranges[i - 1].end)));
    entries.set(id, { id, assetId, mask, dependencies: [...dependsOn], bit: 1 << index, allowed, ranges });
    assets.add(assetId);
  }

  const ordered = new Map();
  const visiting = new Set();
  function visit(id) {
    if (ordered.has(id)) return ordered.get(id).mask;
    requireMetadata(entries.has(id) && !visiting.has(id));
    const group = entries.get(id);
    visiting.add(id);
    let mask = group.bit;
    for (const dependency of group.dependencies) mask |= visit(dependency);
    requireMetadata(group.mask === (mask >>> 0));
    visiting.delete(id);
    ordered.set(id, group);
    return group.mask;
  }
  for (const id of entries.keys()) visit(id);
  return { allBits, ordered };
}

function primaryImports(module, core, group) {
  const primary = Object.create(null);
  for (const entry of WebAssembly.Module.imports(module)) {
    const { name, kind } = entry;
    if (!group.allowed.has(importKey(entry)) || Object.hasOwn(primary, name) ||
        !Object.hasOwn(core, name) || !exportKinds[kind](core[name])) {
      throw new Error("Invalid secondary import");
    }
    primary[name] = core[name];
  }
  if (WebAssembly.Module.exports(module).length) throw new Error("Unexpected secondary export");
  return primary;
}

function snapshotSlots(primary, ranges) {
  const snapshots = [];
  for (const [name, table] of Object.entries(primary)) {
    if (!(table instanceof WebAssembly.Table)) continue;
    const expected = ranges.filter((range) => range.table === name);
    if (expected.at(-1)?.end > table.length) throw new Error("Invalid reserved table range");
    let range = 0;
    const slots = Array.from({ length: table.length }, (_, index) => {
      if (index === expected[range]?.end) range++;
      const fill = index >= expected[range]?.start;
      const before = table.get(index);
      if (fill && before !== null) throw new Error("Reserved table slot already filled");
      return { before, fill };
    });
    snapshots.push({ table, slots });
  }
  if (ranges.some(({ table }) => !Object.hasOwn(primary, table))) throw new Error("Missing dispatch table");
  return snapshots;
}

function checkSlots(snapshots) {
  for (const { table, slots } of snapshots) {
    if (table.length !== slots.length) throw new Error("Unexpected dispatch table size");
    for (const [index, { before, fill }] of slots.entries()) {
      const after = table.get(index);
      if (fill ? typeof after !== "function" : after !== before) throw new Error("Invalid dispatch table patch");
    }
  }
}

// prepare(id) may return the asset resolver's dependency-first array.
function compiled(value) {
  const module = Array.isArray(value) ? value.at(-1) : value;
  if (!(module instanceof WebAssembly.Module)) {
    // A misconfigured synchronous resolver may return an asynchronous result.
    Promise.resolve(module).catch(() => {});
    throw new TypeError("Missing compiled module");
  }
  return module;
}

/**
 * Owns one store's side instances. Group mask positions follow manifest declaration order.
 * WebAssembly.Module reflection cannot inspect start sections, module-defined memories
 * or tables, or active data segments. Safety relies on tools/lazy/audit.mjs at build
 * time and verifyAsset checking SHA-256 pins from trusted metadata. A synchronous
 * provider must supply precompiled modules with the same integrity guarantees.
 * During mutation, the installer enforces the primary-only import allowlist, zero
 * exports, and the reserved dispatch-slot preconditions and postconditions.
 */
export function createModuleInstaller({ inst, manifest, resolver, onSyncLink }) {
  const { ordered, allBits } = validateManifest(manifest);
  if (resolver?.prepareSync !== undefined && typeof resolver.prepareSync !== "function") {
    throw new TypeError("resolver.prepareSync must be a function");
  }
  const sideInstances = new Map();
  let readyMask = 0;
  inst.check();
  inst.onPoison(() => {
    sideInstances.clear();
    resolver = onSyncLink = undefined;
  });

  function poison() {
    inst.poison();
    throw new KernelPoisonedError();
  }

  function resolveMissing(mask) {
    inst.check();
    if (!Number.isInteger(mask) || mask <= 0 || mask > allBits || (mask & ~allBits) !== 0) poison();
    let closure = mask;
    for (const { bit, mask: groupMask } of ordered.values()) {
      if (mask & bit) closure |= groupMask;
    }
    const missing = closure & ~readyMask;
    return [...ordered.values()].filter(({ bit }) => missing & bit).map(({ id }) => id);
  }

  function link(mask, modules) {
    // Another fiber may have installed these members while this one awaited verification.
    const missing = resolveMissing(mask);
    if (!missing.length) return OK;
    try {
      const newBits = inst.call(() => inst.util.guest((core) => {
        let newBits = 0;
        for (const id of missing) {
          const group = ordered.get(id);
          const module = modules.get(id);
          const primary = primaryImports(module, core, group);
          const slots = group.ranges && snapshotSlots(primary, group.ranges);
          const side = new WebAssembly.Instance(module, { primary });
          if (slots) checkSlots(slots);
          sideInstances.set(id, side);
          onSyncLink?.(id);
          inst.check();
          newBits |= group.bit;
        }
        return newBits >>> 0;
      }));
      // Publication takes its own guest guard after the entire closure is linked.
      inst.call(() => inst.util.modulesInstalled(newBits));
      readyMask = (readyMask | newBits) >>> 0;
    } catch {
      poison();
    }
    return OK;
  }

  function cancellation(signal, deadline) {
    inst.check();
    if (signal?.aborted) return failure("aborted");
    if (now() >= deadline) return failure("deadline");
  }

  async function ensure(mask, { signal, deadline = Infinity, timeoutMs } = {}) {
    const missing = resolveMissing(mask);
    const cancelled = cancellation(signal, deadline);
    if (cancelled || !missing.length) return cancelled ?? OK;
    const assetTimeout = Math.min(ASSET_TIMEOUT_MS, timeoutMs ?? Infinity);
    const waitDeadline = Math.min(deadline, now() + assetTimeout);
    if (now() >= waitDeadline) return cancellation(signal, deadline) ?? failure("unavailable");
    const controller = new AbortController();
    const modules = new Map();
    try {
      const pending = Promise.all(missing.map((id) => Promise.resolve().then(async () => {
        controller.signal.throwIfAborted();
        const module = compiled(await resolver.prepare(ordered.get(id).assetId, { signal: controller.signal }));
        if (!controller.signal.aborted) modules.set(id, module);
      })));
      const result = await raceExec({ inst, signal, deadline: waitDeadline }, pending);
      if (result.kind === "poison") throw new KernelPoisonedError();
      const interrupted = cancellation(signal, deadline);
      if (interrupted) return interrupted;
      if (result.kind !== "ok" || now() >= waitDeadline) return failure("unavailable");
      return link(mask, modules);
    } finally {
      modules.clear();
      controller.abort();
    }
  }

  function ensureSync(mask, { signal, deadline = Infinity } = {}) {
    const missing = resolveMissing(mask);
    const cancelled = cancellation(signal, deadline);
    if (cancelled || !missing.length) return cancelled ?? OK;
    if (typeof resolver?.prepareSync !== "function") {
      throw new TypeError("sync module preparation is unavailable");
    }
    const modules = new Map();
    try {
      for (const id of missing) modules.set(id, compiled(resolver.prepareSync(ordered.get(id).assetId)));
    } catch {
      return cancellation(signal, deadline) ?? failure("unavailable");
    }
    return cancellation(signal, deadline) ?? link(mask, modules);
  }

  return Object.freeze({
    ensure, ensureSync, resolveMissing,
    get readyMask() { return readyMask; },
    get sideInstances() { return new Map(sideInstances); },
  });
}
