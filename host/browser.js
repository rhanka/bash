// Browser entry: no `node:` import, directly or transitively. The kernel module is compiled by
// `Bash.precompile(source)`, or at the first awaited call from the default URL next to this file.
import { createFacade, defineCommand, getCommandNames, getJavaScriptCommandNames, getNetworkCommandNames, getPythonCommandNames } from "./core/facade.js";
import { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError } from "./core/errors.js";
import * as bytes from "./core/bytes.js";
import { createAssetResolver } from "./lazy/assets.js";
import { validateEntry } from "./lazy/verify.js";

const DEFAULT_URL = new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url);

let compiled = null;
let compiling = null;

export function assertNotBareSplitPrimary(module) {
  if (WebAssembly.Module.exports(module).some(({ name }) =>
    name === "__take_module_mask" || name === "__take_module_epoch" || name === "__modules_installed")) {
    throw new TypeError("A split primary requires the split browser loader and a complete asset map");
  }
}

async function compileFrom(source) {
  if (source instanceof WebAssembly.Module) return source;
  if (source instanceof ArrayBuffer) return WebAssembly.compile(source);
  if (ArrayBuffer.isView(source)) return WebAssembly.compile(new Uint8Array(source.buffer, source.byteOffset, source.byteLength));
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
      (module) => {
        try {
          assertNotBareSplitPrimary(module);
        } catch (error) {
          compiling = null;
          throw error;
        }
        compiled = module;
      },
      (error) => {
        compiling = null;
        throw error;
      },
    );
    return compiling;
  },
};

function ownRecord(value, keys) {
  if (!value || ![Object.prototype, null].includes(Object.getPrototypeOf(value)) ||
      Reflect.ownKeys(value).length !== keys.length) {
    throw new TypeError("Expected exact split asset record fields");
  }
  return keys.map((key) => {
    const field = Object.getOwnPropertyDescriptor(value, key);
    if (!field || !Object.hasOwn(field, "value")) throw new TypeError(`Missing split asset field ${key}`);
    return field.value;
  });
}

function assetSource(value) {
  if (value instanceof URL || typeof value === "string") {
    const href = value instanceof URL ? value.href : value;
    if (!/^https?:\/\//i.test(href) || /[\s\\]/.test(href)) throw new TypeError("Expected an absolute HTTP(S) asset URL");
    const url = new URL(href);
    if (url.username || url.password || url.hash) throw new TypeError("Invalid split asset URL");
    return url.href;
  }
  if (value instanceof Uint8Array || value instanceof ArrayBuffer || value instanceof Response) return value;
  throw new TypeError("Expected a split asset URL, bytes, or Response");
}

/** The candidate entry supplies trusted metadata keyed by filename stem and its default URLs. */
export function createSplitBrowserLoader({ assets: metadata, installer }, {
  assets: defaults, fetch: request = (...args) => globalThis.fetch(...args),
} = {}) {
  const names = Object.keys(metadata);
  if (!Object.hasOwn(metadata, "primary") || metadata.primary.dependencies.length) {
    throw new TypeError("Expected a primary asset without dependencies");
  }
  const primaryId = metadata.primary.id;
  // Private routing keys keep explicit inputs and URL overrides behind the same verifier.
  const entries = names.map((name, index) => validateEntry({
    ...metadata[name], url: `https://split.invalid/${index}`,
  }));
  const byId = new Map(entries.map((entry) => [entry.id, entry]));
  const sources = new Map();
  const resolver = createAssetResolver(entries, {
    fetch(url, options) {
      const source = sources.get(url);
      if (typeof source === "string") return request(source, options);
      if (source instanceof Response) return source.clone();
      return new Response(source);
    },
  });
  const defaultMap = defaults === undefined ? undefined : ownRecord(defaults, names).map(assetSource);
  let selected;
  const modules = new Map();

  function select(map) {
    if (selected) {
      if (map.some((source, index) => source !== selected[index])) throw new TypeError("Conflicting split asset map");
      return;
    }
    const inputs = map.map((source) => {
      if (source instanceof Uint8Array) return new Uint8Array(source);
      if (source instanceof ArrayBuffer) return source.slice(0);
      return source;
    });
    for (const [index, entry] of entries.entries()) sources.set(entry.url, inputs[index]);
    selected = map;
  }

  async function prepareAssets(ids, options) {
    options?.signal?.throwIfAborted();
    const pending = new Map();
    function visit(key) {
      if (pending.has(key) || modules.has(key)) return;
      for (const dependency of byId.get(key).dependencies) visit(dependency);
      pending.set(key, resolver.prepare(key, options).then((result) => {
        modules.set(key, result.at(-1));
      }));
    }
    for (const id of ids) visit(id);
    await Promise.all(pending.values());
  }

  async function prepare(id, options) {
    await prepareAssets([id], options);
    return modules.get(id);
  }

  function selectDefault() {
    if (selected) return;
    if (!defaultMap) throw new TypeError("Supply a complete split asset map to Bash.precompile()");
    select(defaultMap);
  }

  const storeResolver = Object.freeze({ prepare, prepareSync: (id) => modules.get(id) });
  return Object.freeze({
    syncModule: () => modules.get(primaryId) ?? null,
    async asyncModule() {
      selectDefault();
      return prepare(primaryId);
    },
    async precompile(source) {
      let mode = "all";
      if (source === undefined) selectDefault();
      else {
        const [kind, assets, requested] = ownRecord(source, ["kind", "assets", "mode"]);
        if (kind !== "sentropic-split-v1" || (requested !== "lazy" && requested !== "all")) {
          throw new TypeError("Expected sentropic-split-v1 with lazy or all mode");
        }
        select(ownRecord(assets, names).map(assetSource));
        mode = requested;
      }
      await prepareAssets(mode === "lazy" ? [primaryId] : byId.keys());
    },
    isSplitReady: () => modules.size === entries.length,
    createHooks(baseHooks) {
      return { ...baseHooks, splitLoader: { manifest: installer, resolver: storeResolver } };
    },
  });
}

export function createSplitBrowserFacade(manifest, assets) {
  return createFacade(createSplitBrowserLoader(manifest, { assets }), { browser: true });
}

const { Bash, InMemoryFs, MountableFs } = createFacade(loader, { browser: true });

export { Bash, InMemoryFs, MountableFs, defineCommand, getCommandNames, getNetworkCommandNames, getPythonCommandNames, getJavaScriptCommandNames };
export { AsyncCapabilityError, ExecutionAbortedError, KernelPoisonedError, NotSupportedError };
export const { EMPTY_BYTES, bytesOutput, decodeBytesToUtf8, encodeUtf8ToBytes, latin1FromBytes, stdoutAsBytes, stdoutKind, textOutput, unsafeBytesFromLatin1 } = bytes;
