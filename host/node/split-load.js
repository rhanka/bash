import { createModuleInstaller } from "../core/install.js";

function getBuiltin(name) {
  const proc = globalThis.process;
  if (typeof proc?.getBuiltinModule !== "function") {
    throw new Error("the Node split loader needs process.getBuiltinModule");
  }
  return proc.getBuiltinModule(name);
}

function interfaceKeys(entries, field) {
  if (!Array.isArray(entries)) throw new TypeError(`Invalid split asset ${field}`);
  const imported = field === "imports";
  const names = new Set();
  return Array.from(entries, ({ module, name, kind } = {}) => {
    const identity = JSON.stringify(imported ? [module, name] : [name]);
    if (typeof name !== "string" || !name ||
        (imported && (typeof module !== "string" || !module)) ||
        !["function", "memory", "table", "global", "tag"].includes(kind) || names.has(identity)) {
      throw new TypeError(`Invalid split asset ${field} descriptor`);
    }
    names.add(identity);
    return JSON.stringify(imported ? [module, name, kind] : [name, kind]);
  }).sort();
}

function checkInterface(module, entry) {
  for (const field of ["imports", "exports"]) {
    const actual = interfaceKeys(WebAssembly.Module[field](module), field);
    const expected = entry[field];
    if (actual.length !== expected.length || actual.some((key, index) => key !== expected[index])) {
      throw new Error(`Split asset ${field} mismatch: ${entry.file}`);
    }
  }
}

/** Read verified local modules on demand. Each store links its own side instances. */
export function createNodeSplitLoader({ baseUrl, manifest, installerManifest, readFileSync, createHash, fileURLToPath }) {
  const base = new URL(baseUrl);
  if (base.protocol !== "file:" || base.host || base.search || base.hash ||
      !base.pathname.endsWith("/") || base.pathname.startsWith("//")) {
    throw new TypeError("Expected a local file URL for the split directory");
  }
  const assets = manifest?.assets;
  if (!assets || !Object.hasOwn(assets, "primary")) throw new TypeError("Missing primary split asset");
  const entries = new Map();
  for (const [name, entry] of Object.entries(assets)) {
    if ((name !== "primary" && !/^m-[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name)) ||
        entry?.file !== `${name}.wasm`) {
      throw new TypeError(`Invalid split asset file for ${name}`);
    }
    const { id, file, byteLength, sha256, imports, exports } = entry;
    if (!Number.isSafeInteger(id) || id < 0 || entries.has(id)) {
      throw new TypeError(`Invalid or duplicate split asset ID: ${file}`);
    }
    if (!Number.isSafeInteger(byteLength) || byteLength <= 0 ||
        typeof sha256 !== "string" || !/^[a-f0-9]{64}$/.test(sha256)) {
      throw new TypeError(`Invalid split asset integrity metadata: ${file}`);
    }
    entries.set(id, { file, byteLength, sha256,
      imports: interfaceKeys(imports, "imports"), exports: interfaceKeys(exports, "exports") });
  }
  const primaryId = assets.primary.id;
  const modules = new Map();
  let fs;

  function readAsset(file) {
    fs ??= getBuiltin("node:fs");
    fileURLToPath ??= getBuiltin("node:url").fileURLToPath;
    const path = fileURLToPath(new URL(file, base));
    // The URL includes a trailing separator. Strip it for lstat except at a filesystem root.
    const parentPath = path.slice(0, -file.length);
    const directory = parentPath.length === 1 || /^[A-Za-z]:[/\\]$/.test(parentPath)
      ? parentPath : parentPath.slice(0, -1);
    const parent = fs.lstatSync(directory);
    if (!parent.isDirectory()) throw new Error("Split directory must be a directory without symlinks");
    const before = fs.lstatSync(path);
    if (!before.isFile()) throw new Error(`Split asset must be a regular file without symlinks: ${file}`);
    const { O_RDONLY, O_NOFOLLOW = 0, O_NONBLOCK = 0 } = fs.constants;
    const fd = fs.openSync(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
    try {
      const opened = fs.fstatSync(fd);
      const current = fs.lstatSync(directory);
      if (!opened.isFile() || before.dev !== opened.dev || before.ino !== opened.ino ||
          parent.dev !== current.dev || parent.ino !== current.ino) {
        throw new Error(`Split asset changed while opening: ${file}`);
      }
      return (readFileSync ?? fs.readFileSync)(fd);
    } finally {
      fs.closeSync(fd);
    }
  }

  function prepareSync(assetId) {
    if (!Number.isSafeInteger(assetId) || assetId < 0 || !entries.has(assetId)) {
      throw new Error("Undeclared split asset ID");
    }
    if (modules.has(assetId)) return modules.get(assetId);
    const entry = entries.get(assetId);
    const source = readAsset(entry.file);
    if (!(source instanceof Uint8Array) || source.byteLength !== entry.byteLength) {
      throw new Error(`Split asset byte length mismatch: ${entry.file}`);
    }
    const bytes = new Uint8Array(source);
    createHash ??= getBuiltin("node:crypto").createHash;
    if (createHash("sha256").update(bytes).digest("hex") !== entry.sha256) {
      throw new Error(`Split asset SHA-256 mismatch: ${entry.file}`);
    }
    const module = new WebAssembly.Module(bytes);
    checkInterface(module, entry);
    modules.set(assetId, module);
    return module;
  }

  const resolver = Object.freeze({
    prepareSync,
    prepare: (assetId) => Promise.resolve().then(() => prepareSync(assetId)),
  });
  const syncModule = () => prepareSync(primaryId);
  return Object.freeze({
    syncModule,
    async asyncModule() { return syncModule(); },
    precompile() {
      syncModule();
      return Promise.resolve();
    },
    createHooks(baseHooks) {
      return { ...baseHooks, installer: createModuleInstaller, splitLoader: { manifest: installerManifest, resolver } };
    },
    isSplitReady: () => modules.size === entries.size,
    resolver,
  });
}
