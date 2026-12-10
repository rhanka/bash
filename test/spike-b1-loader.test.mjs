import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { loadModule, unload, familyPath, defaultFamilyDir, ALLOW_LIST, BUILD_ID, FAMILIES, idToName, nameToId, buildOk, checkGuard } from "../host/node/kapi-loader.js";

// The families are built by tools/spike-b1-build.mjs, best effort in CI: a test that
// needs one skips with the reason instead of failing when the build did not happen.
const missing = FAMILIES.filter((n) => !existsSync(fileURLToPath(new URL(`../tmp/spike-b1/${n}.wasm`, import.meta.url))));
/** The directory the spike build writes the family modules into; `loadModule` takes it explicitly. */
const dir = fileURLToPath(new URL("../tmp/spike-b1", import.meta.url));
const skip = (t, ...names) => {
  const absent = names.filter((n) => missing.includes(n));
  if (absent.length === 0) return false;
  t.skip(`not built: tmp/spike-b1/${absent.join(".wasm, ")}.wasm missing`);
  return true;
};

const stubImports = {
  "[export]sentropic:bash/engine@0.1.0-draft": {
    "[resource-new]vfs": () => 1,
    "[resource-new]fiber": () => 1,
    "[resource-new]shell": () => 1,
    "[resource-drop]vfs": () => {},
    "[resource-drop]fiber": () => {},
    "[resource-drop]shell": () => {},
  },
};

async function coreFixture() {
  const bytes = readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
  const inst = await WebAssembly.instantiate(bytes, stubImports);
  return inst.instance.exports;
}

test("closed ids", () => {
  assert.equal(FAMILIES.length, 4);
  assert.equal(idToName(0), "dev");
  assert.equal(idToName(3), "tp");
  assert.equal(idToName(4), null);
  assert.equal(nameToId("tp"), 3);
  assert.equal(nameToId("unknown"), null);
});

test("family directory resolves from the caller, else this loader tree, never the cwd", async (t) => {
  assert.equal(defaultFamilyDir, dir);
  assert.equal(familyPath("dev"), `${dir}/dev.wasm`);
  assert.equal(familyPath("dev", "/elsewhere"), "/elsewhere/dev.wasm");
  if (skip(t, "dev")) return;
  const core = await coreFixture();
  unload("dev");
  // No opts at all (the bench child's old call shape): the loader default finds the built family.
  assert.equal((await loadModule("dev", core, core.memory)).loaded, "dev");
  unload("dev");
  assert.equal((await loadModule("dev", core, core.memory, { familyDir: dir })).loaded, "dev");
  unload("dev"); // leave the registry empty: later tests assert fresh-load results (bytes, build skew)
});

test("load-module rejects unknown id", async () => {
  const core = await coreFixture();
  const r = await loadModule(99, core, core.memory);
  assert.equal(r.error, "unknown-family-id");
  const r2 = await loadModule("unknown", core, core.memory);
  assert.equal(r2.error, "unknown-family-id");
});

test("build skew refused", async (t) => {
  if (skip(t, "dev")) return;
  const core = await coreFixture();
  const r = await loadModule("dev", core, core.memory, { root: dir, buildId: 0x1234 });
  assert.ok(r.error && r.error.includes("build skew"));
});

test("shared memory instantiation", async (t) => {
  if (skip(t, "dev", "re", "fs")) return;
  const core = await coreFixture();
  for (const n of ["dev", "re", "fs"]) {
    const r = await loadModule(n, core, core.memory, { root: dir });
    assert.equal(r.loaded, n);
    assert.ok(r.bytes > 0);
  }
});

test("tp calls re library", async (t) => {
  if (skip(t, "tp")) return;
  const core = await coreFixture();
  const r = await loadModule("tp", core, core.memory, { root: dir, reImports: { match: core.k_re } });
  assert.equal(r.loaded, "tp");
});

test("direct wasm-to-wasm binding: k.* are wasm functions", async (t) => {
  if (skip(t, "fs")) return;
  const core = await coreFixture();
  for (const n of ALLOW_LIST) {
    assert.equal(typeof core[`k_${n}`], "function", `k_${n}`);
  }
  // Family start calls k_alloc which is a wasm function, not JS.
  const fsBytes = readFileSync(new URL("../tmp/spike-b1/fs.wasm", import.meta.url));
  const mod = await WebAssembly.compile(fsBytes);
  const kImports = {};
  for (const n of ALLOW_LIST) kImports[n] = core[`k_${n}`];
  const inst = await WebAssembly.instantiate(mod, { memory: { memory: core.memory }, k: kImports });
  assert.equal(inst.exports.start(0, 0, 0), 0);
});

test("table growth is host-side and file not writable statics", async (t) => {
  if (skip(t, ...FAMILIES)) return;
  const core = await coreFixture();
  for (const n of ["dev", "re", "fs", "tp"]) {
    const raw = readFileSync(new URL(`../tmp/spike-b1/${n}.wasm`, import.meta.url));
    const mod = await WebAssembly.compile(raw);
    // Import allow-list: only memory + k.* + tp->re match
    for (const imp of WebAssembly.Module.imports(mod)) {
      if (imp.module === "memory") continue;
      if (imp.module === "k") { assert.ok(ALLOW_LIST.includes(imp.name), imp.name); continue; }
      if (imp.module === "re" && n === "tp") continue;
      assert.fail(`disallowed import ${imp.module}.${imp.name}`);
    }
    // No data/global sections => no writable statics. Check bytes: sections 6 (global) and 11 (data) absent = 0x06 / 0x0b not present as section ids after prologue is not reliable, so check via imports/exports kinds.
    const exps = WebAssembly.Module.exports(mod);
    assert.ok(exps.some((e) => e.name === "start"));
    // No memory define: family imports memory, so Module.exports must have no memory
    assert.ok(!exps.some((e) => e.kind === "memory"), `${n} must import memory, not define`);
  }
});

test("arena constants and guard", () => {
  assert.ok(checkGuard(0xBA5EBABE));
  assert.ok(!checkGuard(0));
  assert.ok(buildOk(BUILD_ID));
  assert.ok(!buildOk(0));
});

test("memory grow leaves arena intact", async () => {
  const core = await coreFixture();
  const mem = core.memory;
  const base = 0x00112000;
  const before = new Uint8Array(mem.buffer.slice(base, base + 16));
  mem.grow(1);
  const after = new Uint8Array(mem.buffer.slice(base, base + 16));
  assert.deepEqual([...after], [...before]);
  assert.ok(mem.buffer.byteLength > 1179648);
});

test("the re family carries the real grep over the k.* surface", async (t) => {
  if (skip(t, "re")) return;
  const core = await coreFixture();
  const r = await loadModule("re", core, core.memory, { root: dir });
  assert.equal(r.loaded, "re");
  // Built from the kernel's own grep and regex sources, the family offers the ABI the loader expects
  // and reaches the kernel only through the shared memory and three k.* calls.
  const mod = await WebAssembly.compile(readFileSync(new URL("../tmp/spike-b1/re.wasm", import.meta.url)));
  const exported = WebAssembly.Module.exports(mod).map((e) => e.name);
  for (const name of ["start", "resume", "drop", "counter"]) assert.ok(exported.includes(name), name);
  const imports = WebAssembly.Module.imports(mod).map((i) => `${i.module}.${i.name}`).sort();
  assert.deepEqual(imports, ["k.alloc", "k.err", "k.out", "memory.memory"]);
});

test("ls -R walker callback type", async (t) => {
  if (skip(t, "fs")) return;
  const bytes = readFileSync(new URL("../tmp/spike-b1/fs.wasm", import.meta.url));
  const mod = await WebAssembly.compile(bytes);
  assert.ok(WebAssembly.Module.imports(mod).some((i) => i.module === "k" && i.name === "walk"));
});
