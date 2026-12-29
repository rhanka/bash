// Browser entry: no Node built-ins, directly or transitively. The kernel module is compiled by
// `Bash.precompile(source)`, or at the first awaited call from the default URL next to this file.
import { createFacade } from "./core/facade.js";
export { defineCommand, getCommandNames, getJavaScriptCommandNames, getNetworkCommandNames, getPythonCommandNames } from "./core/facade.js";
export { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError } from "./core/errors.js";
export { EMPTY_BYTES, bytesOutput, decodeBytesToUtf8, encodeUtf8ToBytes, latin1FromBytes, stdoutAsBytes, stdoutKind, textOutput, unsafeBytesFromLatin1 } from "./core/bytes.js";

let compiled, compiling;
const { Module } = WebAssembly;

async function compileFrom(source = new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)) {
  const { compile, compileStreaming } = WebAssembly;
  if (source instanceof Module) return source;
  if (source instanceof ArrayBuffer) return compile(source);
  if (ArrayBuffer.isView(source)) return compile(new Uint8Array(source.buffer, source.byteOffset, source.byteLength));
  const r = await (source instanceof URL || typeof source === "string" ? fetch(source) : source);
  if (typeof compileStreaming === "function" && r.headers?.get("Content-Type") === "application/wasm") {
    return compileStreaming(r);
  }
  return compile(await r.arrayBuffer());
}

const loader = {
  syncModule: () => compiled,
  asyncModule: () => loader.precompile().then(() => compiled),
  // Provenance for the default snapshot (spec L2c 4.6): only the package's own production
  // loader core may restore. A caller-supplied module takes the ordinary path even if it
  // carries the helper, and taints this loader for later shells.
  defaultBinding: true,
  precompile(source) {
    loader.customized ||= source !== undefined;
    return compiling ??= compileFrom(source).then((module) => {
      // Bare split primaries must go through the verified asset loader.
      if (Module.exports(module).some((entry) =>
        /^__(take_module_(mask|epoch)|modules_installed)$/.test(entry.name))) {
        throw new TypeError("split primary");
      }
      compiled = module;
    }).catch((error) => {
      compiling = undefined;
      throw error;
    });
  },
};

const { Bash, InMemoryFs, MountableFs } = createFacade(loader, { browser: true });

export { Bash, InMemoryFs, MountableFs };
