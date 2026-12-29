import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createModuleInstaller } from "../../host/core/install.js";
import { createNodeSplitLoader } from "../../host/node/split-load.js";

const header = [0, 97, 115, 109, 1, 0, 0, 0];
const primary = Uint8Array.of(...header, 5, 3, 1, 0, 1, 7, 7, 1, 3, 109, 101, 109, 2, 0);
const jq = Uint8Array.of(...header, 2, 16, 1, 7, 112, 114, 105, 109, 97, 114, 121,
  3, 109, 101, 109, 2, 0, 1);
const yq = Uint8Array.of(...header);
const jqImport = { module: "primary", name: "mem", kind: "memory" };
const bytesByName = { primary, "m-jq": jq, "m-yq": yq };
const installerManifest = {
  allBits: 3,
  groups: [
    { id: "m-jq", assetId: 1, mask: 1, dependsOn: [], imports: [jqImport] },
    { id: "m-yq", assetId: 2, mask: 3, dependsOn: ["m-jq"], imports: [] },
  ],
};

function fixture(t) {
  const root = mkdtempSync(fileURLToPath(new URL("../../tmp/lazy-node-", import.meta.url)));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const options = {
    baseUrl: pathToFileURL(root + "/"),
    manifest: { assets: {} },
    installerManifest,
  };
  for (const [id, [name, bytes]] of Object.entries(bytesByName).entries()) {
    const file = `${name}.wasm`;
    writeFileSync(join(root, file), bytes);
    options.manifest.assets[name] = {
      id, file, byteLength: bytes.byteLength, sha256: createHash("sha256").update(bytes).digest("hex"),
      imports: name === "m-jq" ? [jqImport] : [],
      exports: name === "primary" ? [{ name: "mem", kind: "memory" }] : [],
    };
  }
  return { root, options };
}

test("cold import and loader creation acquire no builtins", async (t) => {
  const { options } = fixture(t);
  const getBuiltin = t.mock.method(process, "getBuiltinModule");
  const cold = await import("../../host/node/split-load.js?cold");
  assert.equal(cold.createNodeSplitLoader(options).isSplitReady(), false);
  assert.deepEqual(getBuiltin.mock.calls, []);
});

test("primary precompile is synchronous and verifies without opening secondaries", async (t) => {
  const { root, options } = fixture(t);
  rmSync(join(root, "m-jq.wasm"));
  rmSync(join(root, "m-yq.wasm"));
  const getBuiltin = t.mock.method(process, "getBuiltinModule");
  const loader = createNodeSplitLoader(options);
  const precompiled = loader.precompile();
  rmSync(join(root, "primary.wasm"));
  const module = loader.syncModule();
  assert.ok(module instanceof WebAssembly.Module);
  assert.deepEqual(WebAssembly.Module.exports(module), options.manifest.assets.primary.exports);
  assert.deepEqual(getBuiltin.mock.calls.map(({ arguments: args }) => args[0]), ["node:fs", "node:url", "node:crypto"]);
  assert.equal(await loader.asyncModule(), module);
  await precompiled;
  assert.equal(loader.isSplitReady(), false);
});

test("verification is on demand and successful secondary modules are reused", async (t) => {
  const { root, options } = fixture(t);
  const reads = [];
  const hashes = [];
  const resolved = [];
  const loader = createNodeSplitLoader({
    ...options,
    readFileSync(fd) {
      const bytes = readFileSync(fd);
      reads.push(bytes.byteLength);
      return bytes;
    },
    createHash(algorithm) {
      hashes.push(algorithm);
      return createHash(algorithm);
    },
    fileURLToPath(url) {
      resolved.push(url.href);
      return fileURLToPath(url);
    },
  });
  const side = loader.resolver.prepareSync(1);
  assert.deepEqual(WebAssembly.Module.imports(side), [jqImport]);
  rmSync(join(root, "m-jq.wasm"));
  assert.equal(loader.resolver.prepareSync(1), side);
  assert.equal(await loader.resolver.prepare(1), side);
  assert.deepEqual(reads, [jq.byteLength]);
  assert.deepEqual(hashes, ["sha256"]);
  assert.deepEqual(resolved, [new URL("m-jq.wasm", options.baseUrl).href]);
  assert.equal(loader.isSplitReady(), false);
  await loader.resolver.prepare(2);
  assert.equal(loader.isSplitReady(), false);
  loader.syncModule();
  assert.equal(loader.isSplitReady(), true);
});

test("bad primary length, digest, and interface fail before caching", (t) => {
  const { options } = fixture(t);
  const entry = options.manifest.assets.primary;
  for (const [key, value, error] of [
    ["byteLength", entry.byteLength + 1, /byte length mismatch/],
    ["sha256", "0".repeat(64), /SHA-256 mismatch/],
    ["exports", [], /exports mismatch/],
  ]) {
    const manifest = structuredClone(options.manifest);
    manifest.assets.primary[key] = value;
    const loader = createNodeSplitLoader({ ...options, manifest });
    assert.throws(() => loader.syncModule(), error);
    assert.equal(loader.isSplitReady(), false);
  }
});

test("secondary preparation fails closed and can retry after a file is repaired", async (t) => {
  const { root, options } = fixture(t);
  const file = join(root, "m-jq.wasm");
  const loader = createNodeSplitLoader(options);
  for (const id of [3, -1, 1.1, "1", NaN]) {
    assert.throws(() => loader.resolver.prepareSync(id), /Undeclared split asset ID/);
  }
  await assert.rejects(loader.resolver.prepare(3), /Undeclared split asset ID/);
  rmSync(file);
  assert.throws(() => loader.resolver.prepareSync(1), { code: "ENOENT" });
  writeFileSync(file, jq.subarray(0, -1));
  assert.throws(() => loader.resolver.prepareSync(1), /byte length mismatch/);
  const tampered = jq.slice();
  tampered[0] = 1;
  writeFileSync(file, tampered);
  assert.throws(() => loader.resolver.prepareSync(1), /SHA-256 mismatch/);
  writeFileSync(file, jq);
  const manifest = structuredClone(options.manifest);
  manifest.assets["m-jq"].imports = [];
  assert.throws(() => createNodeSplitLoader({ ...options, manifest }).resolver.prepareSync(1), /imports mismatch/);
  assert.ok(loader.resolver.prepareSync(1) instanceof WebAssembly.Module);
});

test("secondary paths reject traversal, URL overrides, and out-of-directory symlinks", (t) => {
  const { root, options } = fixture(t);
  const manifest = structuredClone(options.manifest);
  for (const path of ["../m-jq.wasm", "%2e%2e/m-jq.wasm", "file:///m-jq.wasm", "https://example.invalid/m-jq.wasm"]) {
    manifest.assets["m-jq"].file = path;
    assert.throws(() => createNodeSplitLoader({ ...options, manifest }), /Invalid split asset file/);
  }
  const outside = fixture(t);
  const file = join(root, "m-jq.wasm");
  rmSync(file);
  symlinkSync(join(outside.root, "m-jq.wasm"), file);
  assert.throws(() => createNodeSplitLoader(options).resolver.prepareSync(1), /without symlinks/);
  const alias = join(root, "split-alias");
  symlinkSync(outside.root, alias, "dir");
  assert.throws(() => createNodeSplitLoader({ ...options, baseUrl: pathToFileURL(alias + "/") }).syncModule(),
    /Split directory must be a directory without symlinks/);
  for (const baseUrl of ["https://example.invalid/", "file://server/split/", "file:////server/split/"]) {
    assert.throws(() => createNodeSplitLoader({ ...options, baseUrl }), /local file URL/);
  }
});

test("store hooks share compiled modules and install independent side instances", (t) => {
  const { options } = fixture(t);
  const loader = createNodeSplitLoader(options);
  const baseHooks = { inspect: () => {} };
  const firstHooks = loader.createHooks(baseHooks);
  const secondHooks = loader.createHooks({ ...baseHooks, installer: () => assert.fail("Unexpected installer override") });
  assert.equal(firstHooks.inspect, baseHooks.inspect);
  assert.equal(firstHooks.installer, createModuleInstaller);
  assert.equal(secondHooks.installer, createModuleInstaller);
  assert.equal(firstHooks.splitLoader.manifest, installerManifest);
  assert.equal(firstHooks.splitLoader.resolver, loader.resolver);
  assert.notEqual(firstHooks.splitLoader, secondHooks.splitLoader);
  assert.equal(firstHooks.splitLoader.resolver, secondHooks.splitLoader.resolver);

  function store(hooks) {
    const { exports: core } = new WebAssembly.Instance(loader.syncModule());
    const published = [];
    const inst = {
      check() {},
      onPoison() {},
      call: (fn) => fn(),
      util: {
        guest: (fn) => fn(core),
        modulesInstalled: (bits) => published.push(bits),
      },
    };
    return { installer: hooks.installer({ ...hooks.splitLoader, inst }), published };
  }
  const first = store(firstHooks);
  const second = store(secondHooks);
  assert.deepEqual(first.installer.ensureSync(3), { ok: true });
  assert.equal(second.installer.sideInstances.size, 0);
  assert.deepEqual(second.installer.ensureSync(3), { ok: true });
  for (const name of ["m-jq", "m-yq"]) {
    assert.ok(first.installer.sideInstances.get(name) instanceof WebAssembly.Instance);
    assert.notEqual(first.installer.sideInstances.get(name), second.installer.sideInstances.get(name));
  }
  assert.deepEqual(first.published, [3]);
  assert.deepEqual(second.published, [3]);
});
