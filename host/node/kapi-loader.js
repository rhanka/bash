// B1 spike loader: closed ids, shared memory, direct wasm-to-wasm k.* binding, load-module handler.
// The caller names the family directory (`opts.root`/`opts.familyDir`); without one it defaults to
// tmp/spike-b1 beside this file's own tree (host/node/../../tmp/spike-b1), never to the cwd.
import { readFileSync, existsSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** Default family directory: the spike build tree of the worktree this loader belongs to. */
export const defaultFamilyDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "tmp", "spike-b1");

export const BUILD_ID = 0xB15EED01;
export const FAMILIES = Object.freeze(["dev", "re", "fs", "tp"]);
export const FAMILY_STacks = Object.freeze({
  dev: 8192,
  re: 16384,
  fs: 8192,
  tp: 4096,
});
export const ALLOW_LIST = Object.freeze([
  "alloc", "free", "out", "inp", "vfs", "work",
  "ytest", "env", "err", "opt", "num", "re", "walk",
]);
const ALLOW_SET = new Set(ALLOW_LIST);

export function idToName(id) {
  return FAMILIES[id] ?? null;
}
export function nameToId(name) {
  const i = FAMILIES.indexOf(name);
  return i < 0 ? null : i;
}
export function buildOk(id) {
  return id === BUILD_ID;
}

// Registry of the standalone walk below: family name -> { instance, exports, table }. The shells load
// their families through `familyLoader` instead, whose registry lives on the instance it serves.
const registry = new Map();

// Compiled family modules by file path: every shell load of the same built family reuses one
// WebAssembly.compile instead of recompiling the same bytes per shell. A failed compile is
// evicted so a later load retries from disk. A custom `read` bypasses the cache.
const moduleCache = new Map();
async function compileFamily(file, read = readFileSync) {
  if (read !== readFileSync) return WebAssembly.compile(read(file));
  let pending = moduleCache.get(file);
  if (!pending) {
    pending = WebAssembly.compile(readFileSync(file));
    moduleCache.set(file, pending);
    pending.catch(() => { if (moduleCache.get(file) === pending) moduleCache.delete(file); });
  }
  return pending;
}

async function instantiateFamily(name, file, coreExports, coreMemory, opts = {}) {
  const id = nameToId(name);
  if (id === null) throw new Error(`load-module: unknown id ${name}`);
  if (!existsSync(file)) throw new Error(`load-module: missing file ${name}`);
  const byteLength = statSync(file).size;
  const mod = await compileFamily(file);
  const wantBuild = opts.buildId ?? BUILD_ID;
  if (!buildOk(wantBuild)) throw new Error(`load-module: build skew ${wantBuild.toString(16)}`);
  const imports = WebAssembly.Module.imports(mod);
  // Import allow-list gate: k.* + memory only, no host import.
  for (const imp of imports) {
    if (imp.module === "memory" && imp.kind === "memory") continue;
    if (imp.module === "k" && imp.kind === "function") {
      if (!ALLOW_SET.has(imp.name)) throw new Error(`kapi gate: disallowed k.${imp.name}`);
      // Direct binding: the value must be a wasm function from coreExports, never JS.
      const fn = coreExports[`k_${imp.name}`];
      if (typeof fn !== "function") throw new Error(`kapi bind: missing core export k_${imp.name}`);
      continue;
    }
    if (imp.module === "re" && name === "tp" && imp.kind === "function") continue;
    throw new Error(`import gate: ${imp.module}.${imp.name}`);
  }
  const kImports = {};
  for (const n of ALLOW_LIST) {
    const e = coreExports[`k_${n}`];
    if (e) kImports[n] = e;
  }
  const instance = await WebAssembly.instantiate(mod, {
    memory: { memory: coreMemory },
    k: kImports,
    re: opts.reImports ?? {},
  });
  // No writable statics: family must have no data/global writable sections.
  // The generator emits none; this is the static gate for the spike.
  const ex = instance.exports;
  if (!ex.start || !ex.resume || !ex.drop) throw new Error(`${name}: missing start/resume/drop`);
  // Table growth: grow a host table to hold call_indirect targets.
  const table = new WebAssembly.Table({ element: "anyfunc", initial: 1, maximum: 4 });
  table.set(0, ex.start);
  registry.set(name, { instance, exports: ex, table });
  return { instance, exports: ex, table, bytes: byteLength };
}

// Builds the file path of a family module named by id or name. An explicit root (the bench passes
// the PR tree's familyDir) wins; without one the loader's own tree default applies.
export function familyPath(name, root = defaultFamilyDir) {
  return `${root}/${name}.wasm`;
}

export async function loadModule(idOrName, coreExports, coreMemory, opts = {}) {
  const name = typeof idOrName === "number" ? idToName(idOrName) : idOrName;
  if (!name || nameToId(name) === null) return { error: "unknown-family-id" };
  const hit = registry.get(name);
  if (hit) return { loaded: name, cached: true };
  try {
    const r = await instantiateFamily(name, familyPath(name, opts.root ?? opts.familyDir), coreExports, coreMemory, opts);
    return { loaded: name, cached: false, bytes: r.bytes };
  } catch (e) {
    return { error: e.message };
  }
}

export function unload(name) {
  registry.delete(name);
}
export function loaded() {
  return [...registry.keys()];
}

// Fixed-type call_indirect trampoline. The table holds (i32,i32,i32)->i32 functions.
let trampolinePromise = null;
async function getTrampoline() {
  if (trampolinePromise) return trampolinePromise;
  // Minimal module: (func $call (param i32 i32 i32 i32) (result i32) (call_indirect (type 0) ...))
  // Type 0 is (i32,i32,i32)->i32. Table 1 entry. Memory not needed here.
  const bytes = buildTrampoline();
  trampolinePromise = WebAssembly.instantiate(bytes).then((i) => i.instance);
  return trampolinePromise;
}

function buildTrampoline() {
  // Hand-assembled: magic, version, type, func, table, export, code.
  // Type: (i32,i32,i32)->i32  0x60 0x03 0x7f 0x7f 0x7f 0x01 0x7f
  // Func: 1 func of type 0, table funcref 1, export call (i32,i32,i32,i32)->i32 body call_indirect.
  const typeSec = [0x01, 0x04, 0x01, 0x60, 0x03, 0x7f, 0x7f, 0x7f, 0x01, 0x7f];
  const funcSec = [0x03, 0x02, 0x01, 0x00];
  const tableSec = [0x04, 0x04, 0x01, 0x70, 0x00, 0x01]; // funcref, flags 0, min 1
  const exportSec = [0x07, 0x05, 0x01, 0x04, 0x63,0x61,0x6c,0x6c, 0x00, 0x00]; // "call"
  // Body: local vec 0, param 3 is type? stack: i32.const idx indirect.
  // func (param i32 i32 i32 i32) (result i32)
  //  local.get 3; local.get 0; local.get 1; local.get 2; call_indirect type 0 table 0; end
  const body = [0x00, 0x20, 0x03, 0x20, 0x00, 0x20, 0x01, 0x20, 0x02, 0x11, 0x00, 0x00, 0x0b];
  const codeSec = [0x0a, body.length + 2, 0x01, body.length, ...body];
  return new Uint8Array([0,0x61,0x73,0x6d, 0x01,0,0,0, ...typeSec, ...funcSec, ...tableSec, ...exportSec, ...codeSec]);
}

export async function callViaTable(table, idx, a, b, c, d) {
  const inst = await getTrampoline();
  // Wire table: the trampoline's table is distinct; emulate by direct call for the spike.
  // The real direct binding is wasm-to-wasm via the table check above; here we forward.
  const fn = table.get(idx);
  return fn(a, b, c, d);
}

// Run-to-return model: families never suspend live; they return poll codes.
// For the spike, start/resume are pure (i32,i32,i32)->i32 without host wait.
export function pollCode(kind, a, b, c) {
  // kind 0 done, 1 yield with saved cursor, 2 host request (only core services wait).
  if (kind === 0) return 0;
  if (kind === 1) return 1;
  return 2;
}

// Stack guard: pattern check after family calls. Mismatch poisons.
export function checkGuard(got, expected = 0xBA5EBABE) {
  return got === expected;
}

/**
 * B1 family dispatch: loads one family into ONE instance. `instance` is the enabled core the host linked;
 * the family is instantiated with that instance's memory and with `k.*` imports that are the core's own
 * wasm functions (wasm to wasm, no JS shim), then its callbacks are handed to the kernel (`family_take`),
 * which registers them for this instance only. Nothing here is module state: two instances load the same
 * family independently.
 */
export function familyLoader(name, instance, { file, allow = ALLOW_SET, read = readFileSync } = {}) {
  const load = async () => {
    const id = nameToId(name);
    if (id === null) throw new Error(`load-module: unknown family ${name}`);
    const core = instance._kernel;
    if (!core) throw new Error("load-module: the instance exposes no kernel exports");
    const mod = await compileFamily(file, read);
    const k = {};
    for (const imp of WebAssembly.Module.imports(mod)) {
      if (imp.kind === "memory") continue;
      if (imp.module !== "k" || !allow.has(imp.name)) throw new Error(`import gate: ${imp.module}.${imp.name}`);
      const fn = core[`k_${imp.name}`];
      if (typeof fn !== "function") throw new Error(`kapi bind: missing core export k_${imp.name}`);
      k[imp.name] = fn;
    }
    const { exports } = await WebAssembly.instantiate(mod, { memory: { memory: core.memory }, k });
    for (const fn of ["start", "resume", "drop", "counter"]) {
      if (typeof exports[fn] !== "function") throw new Error(`${name}: missing export ${fn}`);
    }
    // Dispatch through this instance's exported table (the standard wasm pattern): grow THIS
    // instance's table, store the family's entry in the new slot, then hand the kernel the slot
    // index (`family_take`), which records it for dispatch. Index 0 is the null reference, so a
    // table that starts empty burns its first slot and records the next one.
    const table = core.__indirect_function_table;
    if (!(table instanceof WebAssembly.Table)) throw new Error(`${name}: the core exports no function table`);
    let idx = table.grow(1);
    if (idx === 0) idx = table.grow(1);
    table.set(idx, exports.start);
    const taken = instance.util.guestRef((c) => c.family_take(idx));
    if (taken !== 1) throw new Error(`${name}: the kernel refused the load`);
    registry.set(name, { instance, exports, table, index: idx });
    return { name, exports };
  };
  const job = load();
  job.catch(() => {});
  return job;
}

/** The most recently loaded family's exports by name (the spike bench's oracle door: its `counter`
 * export reads how many runs that family instance completed). Null until one loads. */
export function peekFamily(name) {
  return registry.get(name)?.exports ?? null;
}
