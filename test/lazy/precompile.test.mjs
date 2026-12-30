import assert from "node:assert/strict";
import { createHash, webcrypto } from "node:crypto";
import { register } from "node:module";
import { test } from "node:test";

// Resolve the generated imports without building a kernel or writing fixtures to dist/.
const generated = {
  [new URL("../../dist/js/kernel/kernel.js", import.meta.url).href]:
    'export function instantiate() { throw new Error("Unexpected production instantiation"); }',
  [new URL("../../dist/js/kernel/commands.js", import.meta.url).href]: "export const COMMAND_NAMES = [];",
};
register(`data:text/javascript,${encodeURIComponent(`
  const generated = ${JSON.stringify(generated)};
  export function resolve(specifier, context, next) {
    const source = context.parentURL && generated[new URL(specifier, context.parentURL).href];
    if (source) return { url: "data:text/javascript," + encodeURIComponent(source), shortCircuit: true };
    return next(specifier, context);
  }
`)}`, import.meta.url);

const { createSplitBrowserFacade, createSplitBrowserLoader } = await import("../../host/browser-split.js");
const { AsyncCapabilityError } = await import("../../host/browser.js");
const { createFacade, bashState } = await import("../../host/core/facade.js");
const { Holder } = await import("../../host/core/holder.js");
const { createModuleInstaller } = await import("../../host/core/install.js");
const { INTERNAL } = await import("../../host/core/instance.js");
const { compact, journal } = await import("../../host/core/journal.js");
if (!globalThis.crypto) Object.defineProperty(globalThis, "crypto", { value: webcrypto });

const wasm = Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0);
const sha256 = createHash("sha256").update(wasm).digest("hex");
const entry = (id, dependencies = []) => ({
  id, dependencies, byteLength: wasm.length, sha256, abiRevision: 1, buildId: "fixture", imports: [], exports: [],
});
const manifest = {
  assets: { primary: entry(0), "m-jq": entry(1), "m-yq": entry(2, [1]) },
  installer: { allBits: 3, groups: [
    { id: "m-jq", assetId: 1, mask: 1, dependsOn: [], slots: [] },
    { id: "m-yq", assetId: 2, mask: 3, dependsOn: ["m-jq"], slots: [] },
  ] },
};
const defaultAssets = Object.fromEntries(Object.keys(manifest.assets).map((name) => [name, `https://assets.example/${name}.wasm`]));
const split = (assets = defaultAssets, mode = "lazy") => ({ kind: "sentropic-split-v1", assets, mode });

function fixture() {
  const requests = [];
  const loader = createSplitBrowserLoader(manifest, { assets: defaultAssets, fetch(url, options) {
    requests.push(url);
    assert.equal(options.redirect, "error");
    return new Response(wasm);
  } });
  return { loader, requests };
}

test("compact descriptors round-trip through Wasm verification and installer metadata", async () => {
  const module = "host:\0雪";
  const name = 'call:"\0雪';
  const wasmString = (str) => [Buffer.byteLength(str), ...Buffer.from(str)];
  const imports = [1, ...wasmString(module), ...wasmString(name), 0, 0];
  const exports = [1, ...wasmString(name), 0, 0];
  const primary = Uint8Array.of(...wasm, 1, 4, 1, 0x60, 0, 0,
    2, imports.length, ...imports, 7, exports.length, ...exports);
  const candidate = structuredClone(manifest);
  Object.assign(candidate.assets.primary, {
    byteLength: primary.length, sha256: createHash("sha256").update(primary).digest("hex"),
    imports: [[module, `f${name}`]], exports: [`f${name}`],
  });
  candidate.assets["m-jq"].imports = [`t${name}`];
  const loader = createSplitBrowserLoader(candidate);
  const [{ imports: restored }] = loader.createHooks().splitLoader.manifest.groups;
  assert.deepEqual(restored, [{ module: "primary", kind: "table", name }]);
  assert.ok(Object.isFrozen(restored) && Object.isFrozen(restored[0]));
  await loader.precompile(split({ ...defaultAssets, primary }));
  assert.deepEqual(WebAssembly.Module.imports(loader.syncModule()), [{ module, name, kind: "function" }]);
  assert.deepEqual(WebAssembly.Module.exports(loader.syncModule()), [{ name, kind: "function" }]);
  const { Bash } = createSplitBrowserFacade(candidate, defaultAssets);
  await Bash.precompile(split({ ...defaultAssets, primary }));
});

test("compact format rejects malformed metadata before fetching, including through the lazy facade", async () => {
  for (const partial of [
    { imports: [["host", "fname", "extra"]] },
    { imports: [["", "fname"]] },
    { imports: ["fname", ["primary", "tname"]] },
    { exports: ["zname"] },
    { exports: ["f"] },
    { exports: ["fname", "tname"] },
    { exports: [{ name: "name", kind: "function" }] },
    { url: defaultAssets.primary },
  ]) {
    const candidate = structuredClone(manifest);
    Object.assign(candidate.assets.primary, partial);
    assert.throws(() => createSplitBrowserLoader(candidate), TypeError);
    const { Bash } = createSplitBrowserFacade(candidate, defaultAssets);
    await assert.rejects(Bash.precompile(), TypeError);
  }
  const candidate = structuredClone(manifest);
  candidate.installer.groups[0].assetId = 9;
  assert.throws(() => createSplitBrowserLoader(candidate), /Expected a secondary installer asset/);
});

test("split precompile rejects invalid options and requires exact own asset keys", async () => {
  const { loader, requests } = fixture();
  const { primary, ...missing } = defaultAssets;
  const invalid = [
    split(missing), split({ ...defaultAssets, extra: primary }), split(Object.create(defaultAssets)),
    split({ ...defaultAssets, [Symbol()]: primary }), split({ ...defaultAssets, get primary() { assert.fail(); } }),
    { ...split(), hashes: {} }, split({ ...defaultAssets, primary: { url: primary, sha256 } }),
    split({ ...defaultAssets, primary: new WebAssembly.Module(wasm) }), split(defaultAssets, "partial"),
    ...["./primary.wasm", "//assets.example/primary.wasm", "data:application/wasm,", "file:///primary.wasm",
      new URL("ftp://assets.example/primary.wasm")].map((url) => split({ ...defaultAssets, primary: url })),
  ];
  for (const input of invalid) await assert.rejects(loader.precompile(input), TypeError);
  assert.deepEqual(requests, []);
  assert.equal(loader.syncModule(), null);
});

test("lazy precompile selects one map, compiles primary, and upgrades on a no-arg call", async () => {
  const { loader, requests } = fixture();
  const { Bash } = createFacade(loader, { browser: true });
  await Bash.precompile(split({ ...defaultAssets, primary: new URL(defaultAssets.primary) }));
  assert.deepEqual(requests, [defaultAssets.primary]);
  assert.equal(loader.isSplitReady(), false);
  assert.equal(await loader.asyncModule(), loader.syncModule());
  await assert.rejects(Bash.precompile(split({ ...defaultAssets, "m-yq": "https://other.example/yq.wasm" })), /Conflicting/);

  const hooks = loader.createHooks({ installer: assert.fail });
  assert.equal(hooks.installer, createModuleInstaller);
  const { splitLoader } = hooks;
  assert(await splitLoader.resolver.prepare(1) instanceof WebAssembly.Module);
  assert.deepEqual(requests, [defaultAssets.primary, defaultAssets["m-jq"]]);
  assert.equal(loader.isSplitReady(), false);
  await Bash.precompile();
  assert.equal(loader.isSplitReady(), true);
  assert.deepEqual(requests, Object.values(defaultAssets));
  assert(splitLoader.resolver.prepareSync(2) instanceof WebAssembly.Module);
});

test("all mode verifies each declared asset and accepts explicit byte and response inputs", async () => {
  const { loader, requests } = fixture();
  await loader.precompile(split(defaultAssets, "all"));
  assert.equal(loader.isSplitReady(), true);
  assert.deepEqual(requests.sort(), Object.values(defaultAssets).sort());

  const explicit = createSplitBrowserLoader(manifest, { fetch() { assert.fail("Unexpected fetch"); } });
  const padded = Uint8Array.of(255, ...wasm, 255);
  await explicit.precompile(split({ primary: padded.subarray(1, -1),
    "m-jq": wasm.buffer, "m-yq": new Response(wasm) }, "all"));
  assert.equal(explicit.isSplitReady(), true);
});

test("split precompile uses SRI only for URL inputs fetched by the captured global fetch", async t => {
  const expectedIntegrity = `sha256-${createHash("sha256").update(wasm).digest("base64")}`;
  const fetch = t.mock.method(globalThis, "fetch", () => new Response(wasm));
  const digest = t.mock.method(crypto.subtle, "digest");
  const loader = createSplitBrowserLoader(manifest);
  await loader.precompile(split({ ...defaultAssets, "m-jq": new Response(wasm), "m-yq": wasm }, "all"));
  assert.equal(fetch.mock.callCount(), 1);
  const [req] = fetch.mock.calls[0].arguments;
  assert.ok(req instanceof Request);
  assert.equal(req.url, defaultAssets.primary);
  assert.equal(req.integrity, expectedIntegrity);
  assert.equal(req.mode, "cors");
  assert.equal(req.redirect, "error");
  assert.equal(req.credentials, "omit");
  assert.equal(digest.mock.callCount(), 2);

  const custom = createSplitBrowserLoader(manifest, { fetch });
  await custom.precompile(split({ ...defaultAssets, "m-jq": wasm.buffer, "m-yq": new Response(wasm) }, "all"));
  assert.equal(fetch.mock.callCount(), 2);
  assert.equal(Object.hasOwn(fetch.mock.calls[1].arguments[1], "integrity"), false);
  assert.equal(digest.mock.callCount(), 5);
});

test("split URLs use the mandatory digest when Request.prototype.integrity is missing", async t => {
  const descriptor = Object.getOwnPropertyDescriptor(Request.prototype, "integrity");
  delete Request.prototype.integrity;
  try {
    const fetch = t.mock.method(globalThis, "fetch", () => new Response(wasm));
    const digest = t.mock.method(crypto.subtle, "digest");
    await createSplitBrowserLoader(manifest, { assets: defaultAssets }).asyncModule();
    assert.equal(Object.hasOwn(fetch.mock.calls[0].arguments[1], "integrity"), false);
    assert.equal(digest.mock.callCount(), 1);
  } finally {
    Object.defineProperty(Request.prototype, "integrity", descriptor);
  }
});

test("fetch and verification failures clear the flight while retaining the selected map", async () => {
  let attempts = 0;
  const loader = createSplitBrowserLoader(manifest, { assets: defaultAssets, fetch(url) {
    if (url === defaultAssets.primary) {
      attempts++;
      if (attempts === 1) throw new Error("Offline");
      if (attempts === 2) return new Response(Uint8Array.of(0, 97, 115, 109, 2, 0, 0, 0));
    }
    return new Response(wasm);
  } });
  const concurrent = await Promise.allSettled([loader.precompile(split()), loader.asyncModule()]);
  assert(concurrent.every(({ status, reason }) => status === "rejected" && reason.message === "Offline"));
  assert.equal(attempts, 1);
  await assert.rejects(loader.asyncModule(), /SHA-256 mismatch/);
  assert.equal(loader.syncModule(), null);
  assert.equal(loader.isSplitReady(), false);
  await loader.precompile();
  assert.equal(attempts, 3);
  assert.equal(loader.isSplitReady(), true);
});

const freshLegacy = (name) => import(`../../host/browser.js?legacy=${name}`);

test("legacy precompile rejects bare split primaries and can retry", async () => {
  const { Bash } = await freshLegacy("marker");
  for (const marker of ["__take_module_mask", "__take_module_epoch", "__modules_installed"]) {
    const name = new TextEncoder().encode(marker);
    // A single immutable i32 global and one export referring to it.
    const marked = new WebAssembly.Module(Uint8Array.of(...wasm, 6, 6, 1, 127, 0, 65, 0, 11,
      7, name.length + 4, 1, name.length, ...name, 3, 0));
    await assert.rejects(Bash.precompile(marked), /split primary/);
  }
  await Bash.precompile(new DataView(Uint8Array.of(255, ...wasm, 255).buffer, 1, wasm.length));
});

test("legacy precompile keeps the first source and taints restore provenance on cache hit", async (t) => {
  const { Bash } = await freshLegacy("first");
  let finish;
  const source = new Promise((resolve) => { finish = resolve; });
  const first = Bash.precompile(source);
  assert.equal(Bash.precompile(new Uint8Array()), first);
  finish(new Response(wasm, { headers: { "Content-Type": "application/octet-stream" } }));
  await first;

  const fetched = [];
  t.mock.method(globalThis, "fetch", (url) => {
    fetched.push(url.pathname);
    return new Response(wasm, { headers: { "Content-Type": "application/wasm" } });
  });
  const { Bash: Default } = await freshLegacy("provenance");
  await Default.precompile();
  assert.match(fetched[0], /\/dist\/js\/kernel\/kernel\.core\.wasm$/);
  assert.equal(bashState(new Default()).holder.expectRestore, true);
  await Default.precompile(new Uint8Array());
  assert.throws(() => new Default(), /Unexpected production instantiation/);
  assert.equal(fetched.length, 1);
});

test("execSync refuses an incomplete split loader before input validation or attachment", () => {
  const { loader } = fixture();
  const { Bash } = createFacade(loader, { browser: true });
  const bash = new Bash();
  const state = bashState(bash);
  state.holder.attachNow = () => assert.fail("Unexpected attach");
  for (const input of [null, "echo hi"]) {
    assert.throws(() => bash.execSync(input, { get env() { assert.fail("Unexpected options read"); } }), {
      name: AsyncCapabilityError.name, message: /await Bash\.precompile\(\)/,
    });
  }
});

test("Holder attachment and journal recovery link fresh side instances from cached modules", async () => {
  const { loader, requests } = fixture();
  const published = [];
  let checkpoints = 0;
  const hooks = { kernel: { instantiate(resolve) {
    assert.equal(resolve("fixture.core.wasm"), loader.syncModule());
    return {
      engine: {
        configure() {},
        Vfs: { create: () => ({
          takeDirty() { checkpoints++; return []; },
          op({ tag }) { assert.equal(tag, "all-paths"); return { tag: "ok", val: { val: [] } }; },
        }) },
        Shell: { create: (_vfs, config) => ({ cwd: () => config.cwd, env: () => config.env }) },
      },
      _util: {
        stop() {},
        guest: (fn) => fn({}),
        modulesInstalled: (mask) => published.push(mask),
      },
    };
  } } };
  await loader.precompile();
  const first = new Holder(loader, hooks, 1024).instance;
  const separate = new Holder(loader, hooks, 1024).instance;
  first.installer.ensureSync(1);
  assert.equal(separate.installer.readyMask, 0);
  separate.installer.ensureSync(1);
  assert.notEqual(first.installer.sideInstances.get("m-jq"), separate.installer.sideInstances.get("m-jq"));

  const { Bash } = createFacade(loader, { browser: true });
  const bash = new Bash({ [INTERNAL]: hooks });
  const state = bashState(bash);
  journal(state);
  const oldHolder = state.holder;
  oldHolder.instance.installer.ensureSync(1);
  const oldSide = oldHolder.instance.installer.sideInstances.get("m-jq");
  const beforeFatal = checkpoints;
  oldHolder.instance.poison();
  state.jc(state, { fatal: true });
  assert.equal(checkpoints, beforeFatal);
  await compact(bash);
  assert.notEqual(state.holder, oldHolder);
  const recovered = state.holder.instance.installer;
  assert.equal(recovered.readyMask, 0);
  assert.equal(recovered.sideInstances.size, 0);
  assert.deepEqual(recovered.ensureSync(1), { ok: true });
  assert.notEqual(recovered.sideInstances.get("m-jq"), oldSide);
  assert.deepEqual(published, [1, 1, 1, 1]);
  assert.equal(requests.length, Object.keys(defaultAssets).length);
});
