// Browser entry: no `node:` import, directly or transitively. The kernel module is compiled by
// `Bash.precompile(source)`, or at the first awaited call from the default URL next to this file.
import { createFacade, defineCommand, getCommandNames, getJavaScriptCommandNames, getNetworkCommandNames, getPythonCommandNames } from "./core/facade.js";
import { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError } from "./core/errors.js";
import * as bytes from "./core/bytes.js";

const DEFAULT_URL = new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url);

let compiled = null;
let compiling = null;

async function compileFrom(source) {
  if (source instanceof WebAssembly.Module) return source;
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) return WebAssembly.compile(source);
  const r = await (source === undefined ? fetch(DEFAULT_URL) : source instanceof URL || typeof source === "string" ? fetch(source) : source);
  const mime = r.headers?.get("Content-Type");
  if (mime === "application/wasm" && typeof WebAssembly.compileStreaming === "function") return WebAssembly.compileStreaming(r);
  return WebAssembly.compile(await r.arrayBuffer());
}

const loader = {
  syncModule: () => compiled,
  asyncModule: () => loader.precompile().then(() => compiled),
  // Provenance for the default snapshot (spec L2c 4.6): only the package's own production
  // loader core may restore. A caller-supplied module takes the ordinary path even if it
  // carries the helper, and taints this loader for later shells.
  defaultBinding: true,
  customized: false,
  precompile(source) {
    if (source !== undefined) loader.customized = true;
    if (compiled) return Promise.resolve();
    compiling ??= compileFrom(source).then(
      (m) => { compiled = m; },
      (error) => {
        compiling = null;
        throw error;
      },
    );
    return compiling;
  },
};

// B1 family dispatch is internal and test-only: a browser bundle fetches no family module, so the
// entry refuses the request instead of silently running the monolith.
const loadFamily = (name) => {
  throw new NotSupportedError(`family ${name} cannot be loaded in the browser entry`);
};

const { Bash, InMemoryFs, MountableFs } = createFacade(loader, { browser: true, loadFamily });

export { Bash, InMemoryFs, MountableFs, defineCommand, getCommandNames, getNetworkCommandNames, getPythonCommandNames, getJavaScriptCommandNames };
export { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError };
export const { EMPTY_BYTES, bytesOutput, decodeBytesToUtf8, encodeUtf8ToBytes, latin1FromBytes, stdoutAsBytes, stdoutKind, textOutput, unsafeBytesFromLatin1 } = bytes;
