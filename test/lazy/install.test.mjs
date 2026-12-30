import assert from "node:assert/strict";
import { test } from "node:test";
import { linkEngine } from "../../host/core/abi/split-binding.js";
import { KernelPoisonedError } from "../../host/core/errors.js";
import { createModuleInstaller } from "../../host/core/install.js";
import { now } from "../../host/core/clock.js";
import { raceExec } from "../../host/core/race.js";
import { createAssetResolver } from "../../host/lazy/assets.js";
import { installerManifestOf } from "../../tools/lazy/stage.mjs";

const header = [0, 97, 115, 109, 1, 0, 0, 0];
const section = (id, body) => [id, body.length, ...body];
const name = (s) => [s.length, ...new TextEncoder().encode(s)];
const tableImport = { module: "primary", name: "table", kind: "table" };

function secondaryBytes(slot, { namespace = "primary", patch = true, min = 3,
  tables = ["table"], patchTable = 0 } = {}) {
  const imports = tables.flatMap((table) => [...name(namespace), ...name(table), 1, 0x70, 0, min]);
  const element = patchTable === 0 ? [0, 0x41, slot, 0x0b, 1, 0] : [2, patchTable, 0x41, slot, 0x0b, 0, 1, 0];
  return Uint8Array.from([
    ...header,
    ...section(1, [1, 0x60, 0, 0]),
    ...section(2, [tables.length, ...imports]),
    ...section(3, [1, 0]),
    ...(patch ? section(9, [1, ...element]) : []),
    ...section(10, [1, 2, 0, 0x0b]),
  ]);
}

const secondary = (slot, options) => new WebAssembly.Module(secondaryBytes(slot, options));

// Reverse declaration order to check both topological linking and declaration-order bits.
const manifest = {
  allBits: 3,
  groups: [
    { id: "m-yq", assetId: 2, mask: 3, dependsOn: ["m-jq"], imports: [tableImport], slots: [{ table: "table", start: 1, count: 1 }] },
    { id: "m-jq", assetId: 1, mask: 2, dependsOn: [], imports: [tableImport], slots: [{ table: "table", start: 0, count: 1 }] },
  ],
};

function owner(core = {}) {
  const waiters = new Set();
  const inst = {
    waiters,
    poisoned: false,
    callsToPoison: 0,
    check() { if (this.poisoned) throw new KernelPoisonedError(); },
    call(fn) { this.check(); return fn(); },
    onPoison(wake) { waiters.add(wake); return () => waiters.delete(wake); },
    poison() {
      this.callsToPoison++;
      if (this.poisoned) return;
      this.poisoned = true;
      this.util.stop();
      for (const wake of waiters) wake();
      waiters.clear();
    },
  };
  // The installer itself must poison, even when an adapter does not notify on traps.
  inst.util = linkEngine(() => core, { moduleBits: 3 }, [])._util;
  return inst;
}

function fixture({ first = secondary(0), second = secondary(1), prepare, slots = manifest, primary } = {}) {
  const table = new WebAssembly.Table({ element: "anyfunc", initial: 3 });
  const events = [];
  const core = {
    table,
    __take_module_mask: () => 0,
    __take_module_epoch: () => 0n,
    __modules_installed: (bits) => events.push(["publish", bits]),
    ...primary,
  };
  const inst = owner(core);
  const modules = new Map([[1, first], [2, second]]);
  const resolve = (id) => modules.get(id);
  const installer = createModuleInstaller({
    inst, manifest: slots,
    resolver: {
      prepare(id, options) {
        // Preparation is outside the binding's busy/guest guard.
        inst.util.guest(() => {});
        events.push(["prepare", id]);
        return prepare ? prepare(id, options, resolve) : resolve(id);
      },
      prepareSync: resolve,
    },
    onSyncLink: (id) => events.push(["link", id]),
  });
  return { inst, installer, table, events };
}

test("race priority is poison, then abort, then deadline, then delivery", async () => {
  const inst = owner();
  const abort = new AbortController();
  const promise = Promise.resolve(42);
  assert.deepEqual(await raceExec({ inst }, promise), { kind: "ok", value: 42 });
  assert.deepEqual(await raceExec({ inst, deadline: now() - 1 }, promise), { kind: "deadline" });
  abort.abort();
  const options = { inst, signal: abort.signal, deadline: now() - 1 };
  assert.deepEqual(await raceExec(options, promise), { kind: "abort" });
  inst.poison();
  assert.deepEqual(await raceExec(options, promise), { kind: "poison" });
});

test("race detaches listeners and timers and observes a rejection after cancellation", async (t) => {
  const inst = owner();
  const abort = new AbortController();
  const add = t.mock.method(abort.signal, "addEventListener");
  const remove = t.mock.method(abort.signal, "removeEventListener");
  const set = t.mock.method(globalThis, "setTimeout");
  const clear = t.mock.method(globalThis, "clearTimeout");
  const { promise, reject } = Promise.withResolvers();
  const result = raceExec({ inst, signal: abort.signal, deadline: now() + 5000 }, promise);
  assert.equal(inst.waiters.size, 1);
  abort.signal.dispatchEvent(new Event("abort"));
  await Promise.resolve();
  abort.abort();
  inst.poison();
  assert.deepEqual(await result, { kind: "poison" });
  assert.equal(remove.mock.calls[0].arguments[1], add.mock.calls[0].arguments[1]);
  assert.equal(clear.mock.calls[0].arguments[0], set.mock.calls[0].result);
  assert.equal(inst.waiters.size, 0);
  reject(new Error("late"));
  await new Promise((resolve) => setImmediate(resolve));
  await raceExec({ inst: owner(), deadline: now() + 5000 }, Promise.resolve());
  assert.equal(clear.mock.calls[1].arguments[0], set.mock.calls[1].result);
});

test("the whole closure is prepared before linking, ordered, and published once per store", async () => {
  const { inst, installer, table, events } = fixture();
  const other = fixture();
  assert.deepEqual(installer.resolveMissing(1), ["m-jq", "m-yq"]);
  assert.deepEqual(await installer.ensure(1), { ok: true });
  assert.deepEqual(events, [["prepare", 1], ["prepare", 2],
    ["link", "m-jq"], ["link", "m-yq"], ["publish", 3]]);
  assert.equal(installer.readyMask, 3);
  assert.equal(typeof table.get(0), "function");
  assert.equal(typeof table.get(1), "function");
  assert.equal(table.get(2), null);
  assert.deepEqual(await installer.ensure(3), { ok: true });
  assert.equal(events.length, 5);
  assert.equal(other.installer.readyMask, 0);
  assert.equal(other.table.get(0), null);
  assert(installer.sideInstances.get("m-jq") instanceof WebAssembly.Instance);
  inst.poison();
  assert.equal(installer.sideInstances.size, 0);
});

test("a preparation failure leaves the store reusable and omits resolver diagnostics", async () => {
  let fail = true;
  const { installer, table, events, inst } = fixture({ prepare(id, _options, resolve) {
    if (fail && id === 2) throw new Error("https://example.invalid/private/path");
    return resolve(id);
  } });
  assert.deepEqual(await installer.ensure(3), { ok: false, kind: "unavailable" });
  assert.equal(inst.poisoned, false);
  assert.equal(installer.readyMask, 0);
  assert.equal(table.get(0), null);
  assert.deepEqual(events, [["prepare", 1], ["prepare", 2]]);
  fail = false;
  assert.deepEqual(await installer.ensure(3), { ok: true });
});

test("the real asset resolver authenticates async preparation and rejects sync preparation", async () => {
  const assets = new Map();
  let tamper = true;
  const metadata = await Promise.all([0, 1].map(async (slot) => {
    const bytes = secondaryBytes(slot);
    const url = `https://example.invalid/group-${slot}`;
    assets.set(url, bytes);
    const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    return {
      id: slot + 1, url, byteLength: bytes.length,
      sha256: Array.from(hash, (byte) => byte.toString(16).padStart(2, "0")).join(""),
      dependencies: slot ? [1] : [], abiRevision: 1, buildId: "test",
      imports: [tableImport], exports: [],
    };
  }));
  const resolver = createAssetResolver(metadata, { fetch: async (url) => {
    const bytes = assets.get(url);
    return new Response(tamper && url.endsWith("-1") ? secondaryBytes(0) : bytes);
  } });
  const table = new WebAssembly.Table({ element: "anyfunc", initial: 3 });
  const published = [];
  const inst = owner({ table, __take_module_mask: () => 0, __take_module_epoch: () => 0n,
    __modules_installed: (mask) => published.push(mask) });
  const installer = createModuleInstaller({ inst, resolver, manifest });
  assert.throws(() => installer.ensureSync(3), {
    name: "TypeError", message: "sync module preparation is unavailable",
  });
  assert.equal(installer.readyMask, 0);
  assert.equal(inst.poisoned, false);
  assert.deepEqual(await installer.ensure(3), { ok: false, kind: "unavailable" });
  assert.equal(table.get(0), null);
  assert.deepEqual(published, []);
  tamper = false;
  assert.deepEqual(await installer.ensure(3), { ok: true });
  assert.deepEqual(published, [3]);
});

test("an invalid optional sync provider is rejected when the installer is created", () => {
  const resolver = { async prepare() {}, prepareSync: null };
  assert.throws(() => createModuleInstaller({ inst: owner(), resolver, manifest }), {
    name: "TypeError", message: "resolver.prepareSync must be a function",
  });
});

for (const [label, second] of [
  ["a LinkError", secondary(1, { min: 4 })],
  ["a foreign import", secondary(1, { namespace: "foreign" })],
  ["a missing patch", secondary(1, { patch: false })],
  ["an unexpected patch", secondary(2)],
]) {
  test(`${label} after the first link explicitly poisons the store`, async () => {
    const { installer, inst, table, events } = fixture({ second });
    await assert.rejects(installer.ensure(3), KernelPoisonedError);
    assert.equal(inst.callsToPoison, 1);
    assert.equal(installer.readyMask, 0);
    assert.equal(installer.sideInstances.size, 0);
    assert.equal(typeof table.get(0), "function");
    assert.deepEqual(events, [["prepare", 1], ["prepare", 2], ["link", "m-jq"]]);
  });
}

test("reserved slots must be null before instantiation", () => {
  const { installer, inst, table } = fixture();
  new WebAssembly.Instance(secondary(0), { primary: { table } });
  const previous = table.get(0);
  assert.throws(() => installer.ensureSync(2), KernelPoisonedError);
  assert.equal(inst.callsToPoison, 1);
  assert.equal(table.get(0), previous);
});

test("a readiness publication trap poisons the store before its host mask advances", () => {
  const { installer, inst, table } = fixture({ primary: {
    __modules_installed() { throw new WebAssembly.RuntimeError("publication failed"); },
  } });
  assert.throws(() => installer.ensureSync(3), KernelPoisonedError);
  assert.equal(inst.callsToPoison, 1);
  assert.equal(installer.readyMask, 0);
  assert.equal(installer.sideInstances.size, 0);
  assert.equal(typeof table.get(1), "function");
});

test("sync and async installs share the guarded publication and skip already linked modules", async () => {
  const { installer, events } = fixture();
  assert.deepEqual(installer.ensureSync(2), { ok: true });
  assert.deepEqual(installer.ensureSync(2), { ok: true });
  assert.deepEqual(await installer.ensure(1), { ok: true });
  assert.deepEqual(events, [["link", "m-jq"], ["publish", 2],
    ["prepare", 2], ["link", "m-yq"], ["publish", 1]]);
});

test("overlapping installs link once per group", async () => {
  const { installer, events } = fixture();
  assert.deepEqual(await Promise.all([installer.ensure(3), installer.ensure(3)]), [{ ok: true }, { ok: true }]);
  assert.deepEqual(events.filter(([type]) => type !== "prepare"), [
    ["link", "m-jq"], ["link", "m-yq"], ["publish", 3],
  ]);
});

test("asset timeout is capped at 5000 ms and stays distinct from exec abort and deadline", async (t) => {
  const realClock = Object.getOwnPropertyDescriptor(globalThis, "performance");
  let time = 10;
  Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => time } });
  t.after(() => Object.defineProperty(globalThis, "performance", realClock));
  const timer = t.mock.method(globalThis, "setTimeout", () => undefined);
  const seen = [];
  const { installer, table, inst } = fixture({ prepare(_id, { signal }) {
    seen.push(signal);
    return new Promise(() => {});
  } });
  for (const [timeoutMs, expected] of [[10_000, 5000], [undefined, 5000], [null, 5000], [20, 20]]) {
    const assetWait = installer.ensure(2, { timeoutMs, deadline: 20_000 });
    await Promise.resolve();
    const [fire, delay] = timer.mock.calls.at(-1).arguments;
    assert.equal(delay, expected);
    time += delay;
    fire();
    assert.deepEqual(await assetWait, { ok: false, kind: "unavailable" });
  }

  const execWait = installer.ensure(2, { deadline: time + 30 });
  await Promise.resolve();
  const [fire, delay] = timer.mock.calls.at(-1).arguments;
  assert.equal(delay, 30);
  time += delay;
  fire();
  assert.deepEqual(await execWait, { ok: false, kind: "deadline" });

  const abort = new AbortController();
  const abortedWait = installer.ensure(2, { signal: abort.signal });
  await Promise.resolve();
  abort.abort();
  assert.deepEqual(await abortedWait, { ok: false, kind: "aborted" });
  assert.equal(seen.length, 6);
  assert(seen.every((signal) => signal.aborted));
  assert.equal(installer.readyMask, 0);
  assert.equal(table.get(0), null);
  assert.equal(inst.poisoned, false);
});

test("manifest rejects malformed masks, invalid and duplicate IDs, and dependency cycles", () => {
  const [yq, jq] = manifest.groups;
  for (const groups of [[yq, yq], [{ ...yq, mask: 1 }, jq], [yq, { ...jq, dependsOn: [yq.id] }],
    [yq, { ...jq, dependsOn: ["missing"] }]]) {
    assert.throws(() => fixture({ slots: { allBits: 3, groups } }), /Invalid module installer manifest/);
  }
  for (const assetId of [undefined, yq.id, -1, 0.5, jq.assetId]) {
    const groups = [{ ...yq, assetId }, jq];
    assert.throws(() => fixture({ slots: { allBits: 3, groups } }), /Invalid module installer manifest/);
  }
  assert.throws(() => fixture({ slots: { ...manifest, allBits: 7 } }), /Invalid module installer manifest/);
  for (const invalid of [0, -1, 4, 0.5, 2 ** 32]) {
    const { installer, inst } = fixture();
    assert.throws(() => installer.resolveMissing(invalid), KernelPoisonedError);
    assert.equal(inst.callsToPoison, 1);
  }
});

test("staging metadata maps audited dispatch ranges to export names and declaration masks", () => {
  const config = { eagerPrefixes: [], groups: manifest.groups.map(({ id, dependsOn }) => ({
    name: id, commands: [id.slice(2)], dependsOn, symbolPrefixes: [`path::${id.slice(2)}::`],
  })) };
  const assetIds = new Map(manifest.groups.map(({ id, assetId }) => [id, assetId]));
  const audit = manifest.groups.map(({ id, imports, slots }) => ({
    name: id, imports, dispatchImport: "table", patchRanges: slots.map(({ start, count }) => ({ table: 0, start, count })),
  }));
  const metadata = installerManifestOf(config, audit, assetIds);
  assert.deepEqual(metadata, manifest);
});

test("stages and installs two-table groups using only the audited dispatch table for patches", () => {
  const config = { eagerPrefixes: [], groups: [
    { name: "m-jq", commands: ["jq"], dependsOn: [], symbolPrefixes: ["path::jq::"] },
  ] };
  const assetIds = new Map([["m-jq", 1]]);
  const tables = ["lazy_table", "lazy_table_75"];
  const first = secondary(0, { tables, patchTable: 1 });
  const audit = {
    name: "m-jq",
    imports: WebAssembly.Module.imports(first),
    dispatchImport: "lazy_table_75",
    patchRanges: [{ table: 1, start: 0, count: 1 }],
  };
  const stage = (dispatchImport) => installerManifestOf(config, [{ ...audit, dispatchImport }], assetIds);
  for (const invalid of [undefined, "missing"]) {
    assert.throws(() => stage(invalid), /Invalid audited dispatch import for m-jq/);
  }
  const wrongKind = { ...audit, imports: [
    audit.imports[0], { ...audit.imports[1], kind: "memory" },
  ] };
  assert.throws(() => installerManifestOf(config, [wrongKind], assetIds), /Invalid audited dispatch import for m-jq/);
  const metadata = stage(audit.dispatchImport);
  const [group] = metadata.groups;
  assert.deepEqual(group.slots, [{ table: "lazy_table_75", start: 0, count: 1 }]);
  for (const invalid of [
    [{ ...group.slots[0], table: "missing" }],
    [...group.slots, { table: "lazy_table", start: 1, count: 1 }],
  ]) {
    assert.throws(() => fixture({ slots: { ...metadata, groups: [{ ...group, slots: invalid }] } }),
      /Invalid module installer manifest/);
  }

  const registry = new WebAssembly.Table({ element: "anyfunc", initial: 3 });
  const dispatch = new WebAssembly.Table({ element: "anyfunc", initial: 3 });
  new WebAssembly.Instance(secondary(0), { primary: { table: registry } });
  const registryEntry = registry.get(0);
  const primary = { lazy_table: registry, lazy_table_75: dispatch };
  const wrong = fixture({ first, primary, slots: stage("lazy_table") });
  assert.throws(() => wrong.installer.ensureSync(1), KernelPoisonedError);
  assert.equal(wrong.installer.readyMask, 0);
  assert.equal(dispatch.get(0), null);

  const { installer, events } = fixture({ first, primary, slots: metadata });
  assert.deepEqual(installer.ensureSync(1), { ok: true });
  assert.deepEqual(events, [["link", "m-jq"], ["publish", 1]]);
  assert.equal(registry.get(0), registryEntry);
  assert.equal(typeof dispatch.get(0), "function");
});
