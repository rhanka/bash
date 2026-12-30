import { instantiateEngine } from "./core/abi/split-binding.js";
import { createFacade } from "./core/facade.js";
import { createModuleInstaller } from "./core/install.js";
import { createAssetResolver } from "./lazy/assets.js";

const importExportKinds = { __proto__: null, f: "function", m: "memory", t: "table", g: "global", x: "tag" };

const splitKernel = {
  instantiate(getCoreModule, _imports, instantiateCore, options) {
    return instantiateEngine(getCoreModule, instantiateCore, options, "kernel.core.wasm");
  },
};

function ownRecord(value, keys, prototype = Object.prototype) {
  if (!value || ![prototype, null].includes(Object.getPrototypeOf(value)) ||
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

function decodeDescriptor(code) {
  if (typeof code !== "string") throw new TypeError("Expected a split descriptor string");
  return { name: code.slice(1), kind: importExportKinds[code[0]] };
}

function decodeImport(value, primaryExports) {
  if (typeof value === "number") {
    if (!Number.isSafeInteger(value) || value < 0 || value >= primaryExports.length) {
      throw new TypeError("Invalid primary export index");
    }
    return { module: "primary", ...primaryExports[value] };
  }
  if (!Array.isArray(value)) return { module: "primary", ...decodeDescriptor(value) };
  const [module, code, length] = ownRecord(value, ["0", "1", "length"], Array.prototype);
  if (length !== 2) throw new TypeError("Expected a split import tuple");
  return { module, ...decodeDescriptor(code) };
}

function decodeAsset(value, index, primaryExports = []) {
  const [id, byteLength, sha256, buildId, abiRevision, dependencies, imports, exports] = ownRecord(value,
    ["id", "byteLength", "sha256", "buildId", "abiRevision", "dependencies", "imports", "exports"]);
  if (!Array.isArray(imports) || !Array.isArray(exports)) throw new TypeError("Expected split descriptor lists");
  return { id, byteLength, sha256, buildId, abiRevision, dependencies, url: `https://split.invalid/${index}`,
    imports: Array.from(imports, (item) => decodeImport(item, primaryExports)), exports: Array.from(exports, decodeDescriptor) };
}

/** The candidate entry supplies trusted metadata keyed by filename stem and its default URLs. */
export function createSplitBrowserLoader({ assets: metadata, installer }, {
  assets: defaults, fetch: request = (...args) => globalThis.fetch(...args),
} = {}) {
  const names = Object.keys(metadata);
  const primaryIndex = names.indexOf("primary");
  if (primaryIndex < 0) throw new TypeError("Missing primary asset");
  const decodedPrimary = decodeAsset(metadata.primary, primaryIndex);
  // Private routing keys keep explicit inputs and URL overrides behind the same verifier.
  const sources = new Map();
  const resolver = createAssetResolver(names.map((name, index) => index === primaryIndex
    ? decodedPrimary : decodeAsset(metadata[name], index, decodedPrimary.exports)), {
    fetch(url, options) {
      const source = sources.get(url);
      if (typeof source === "string") return request(source, options);
      if (source instanceof Response) return source.clone();
      return new Response(source);
    },
  });
  const { entries } = resolver;
  const primary = entries[primaryIndex];
  if (primary.dependencies.length) throw new TypeError("Expected a primary asset without dependencies");
  const primaryId = primary.id;
  const byId = new Map(entries.map((entry) => [entry.id, entry]));
  const installerManifest = { ...installer, groups: Array.from(installer.groups, (group) => {
    const [id, assetId, dependsOn, mask, slots] = ownRecord(group, ["id", "assetId", "dependsOn", "mask", "slots"]);
    const asset = byId.get(assetId);
    if (!asset || asset === primary) throw new TypeError("Expected a secondary installer asset");
    return { id, assetId, dependsOn, mask, slots, imports: asset.imports };
  }) };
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
      return {
        kernel: splitKernel,
        ...baseHooks,
        installer: createModuleInstaller,
        splitLoader: { manifest: installerManifest, resolver: storeResolver },
      };
    },
  });
}

export function createSplitBrowserFacade(manifest, assets) {
  // Expand the private manifest on first use.
  let loader;
  const initialize = () => loader ??= createSplitBrowserLoader(manifest, { assets });
  return createFacade({
    syncModule: () => loader?.syncModule() ?? null,
    isSplitReady: () => loader?.isSplitReady() ?? false,
    async asyncModule() { return initialize().asyncModule(); },
    async precompile(source) { return initialize().precompile(source); },
    createHooks: (hooks) => initialize().createHooks(hooks),
  }, { browser: true });
}
