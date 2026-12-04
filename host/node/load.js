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

/** Loads the bundled Node FS adapters synchronously on first use (keeps them off cold import). */
export function lazyAdapter(name) {
  let real = null;
  const resolve = () => {
    if (!real) {
      if (!adapters) {
        loadCjs ??= getBuiltin("node:module").createRequire(import.meta.url);
        adapters = loadCjs("./adapters.js");
      }
      real = adapters[name];
    }
    return real;
  };
  const stub = (function () {}).bind();
  const proxy = new Proxy(stub, {
    construct(_, args, newTarget) {
      const C = resolve();
      return Reflect.construct(C, args, newTarget === proxy ? C : newTarget);
    },
    get(_, prop, receiver) {
      if (prop === Symbol.hasInstance) return (inst) => real !== null && inst instanceof real;
      if (prop === "name" && !real) return name;
      const C = resolve();
      return Reflect.get(C, prop, receiver === proxy ? C : receiver);
    },
    getOwnPropertyDescriptor(_, prop) {
      return Reflect.getOwnPropertyDescriptor(resolve(), prop);
    },
    ownKeys() {
      return Reflect.ownKeys(resolve());
    },
    has(_, prop) {
      return Reflect.has(resolve(), prop);
    },
  });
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
