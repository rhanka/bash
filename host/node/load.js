// Node loader: reads the core module from disk and compiles it synchronously, once per process.
// The only place of the core path that uses Node built-ins. They are loaded synchronously and
// lazily through `process.getBuiltinModule` (a deferred lookup, not a static import), so the
// first Wasm read happens on construction and bundlers keep this module separate.
import { addHostPathHints } from "../core/driver.js";

const CORE = new URL("../../dist/js/kernel/kernel.core.wasm", import.meta.url);

let compiled = null;
let fsMod = null;
let urlMod = null;
let adapters = null;
let loadCjs = null;

function getBuiltin(name) {
  const proc = globalThis.process;
  const fn = proc?.getBuiltinModule;
  if (typeof fn !== "function") throw new Error("the Node loader needs process.getBuiltinModule");
  return fn.call(proc, name);
}

/** Synchronously resolves the Node built-ins for the first construction. */
function nodeBuiltins() {
  fsMod ??= getBuiltin("node:fs");
  urlMod ??= getBuiltin("node:url");
  return { fs: fsMod, url: urlMod };
}

/**
 * Loads the bundled Node FS adapters synchronously on first use (keeps them off cold import).
 * The export is a Proxy over a bound function (no non-configurable own key). On first use the
 * real class's own properties are copied onto that target, every trap then operates on the
 * target, so reflection, freezing and statics behave like a plain class. `apply` and
 * `construct` go to the real class, and its `prototype.constructor` points back to the export.
 * Residue: Function.prototype.toString shows native code for a Proxy, not the class source, and util.inspect
 * prints a bound function before first use (owner-accepted 04/12).
 */
export function lazyAdapter(name) {
  let real = null;
  const target = (function () {}).bind();
  const handler = {};
  const proxy = new Proxy(target, handler);
  for (const trap of Reflect.ownKeys(Reflect)) {
    handler[trap] = (_, ...args) => {
      if (!real) {
        if (!adapters) {
          loadCjs ??= getBuiltin("node:module").createRequire(import.meta.url);
          adapters = loadCjs("./adapters.js");
        }
        real = adapters[name];
        Object.defineProperties(target, Object.getOwnPropertyDescriptors(real));
        real.prototype.constructor = proxy;
      }
      return Reflect[trap](trap === "apply" || trap === "construct" ? real : target, ...args);
    };
  }
  return proxy;
}

/** Compiles the kernel core module (cached for the process). */
export function nodeKernelModule() {
  if (!compiled) {
    const builtins = nodeBuiltins();
    addHostPathHints(globalThis.process.cwd(), builtins.url.fileURLToPath(new URL("../..", import.meta.url)).replace(/\/$/, ""));
    compiled = new WebAssembly.Module(builtins.fs.readFileSync(CORE));
  }
  return compiled;
}

/** The loader object of the facade for Node: the package's own production loader core. */
export const nodeLoader = {
  syncModule: nodeKernelModule,
  asyncModule: () => Promise.resolve(nodeKernelModule()),
  precompile: () => {
    nodeKernelModule();
    return Promise.resolve();
  },
  defaultBinding: true,
};
