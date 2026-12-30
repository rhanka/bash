import { isDeepStrictEqual } from "node:util";
import { validateEntry } from "../../host/lazy/verify.js";

// One kind character precedes the name. Only non-primary imports carry a module tuple.
const kindCodes = { function: "f", memory: "m", table: "t", global: "g", tag: "x" };
const encodeDescriptor = ({ kind, name }) => kindCodes[kind] + name;

function validateBrowserAsset(asset) {
  if (Object.hasOwn(asset, "url")) throw new TypeError("The browser asset URL must be a separate literal");
  return validateEntry({ ...asset, url: "https://split.invalid/" });
}

function compactBrowserManifest({ assets, installer }) {
  const byId = new Map(Object.values(assets).map((asset) => [asset.id, asset]));
  const groups = installer.groups.map(({ imports, ...group }) => {
    if (!Array.isArray(imports) || !isDeepStrictEqual(imports, byId.get(group.assetId)?.imports)) {
      throw new TypeError("Installer imports must match the browser asset");
    }
    return group;
  });
  const primary = validateBrowserAsset(assets.primary);
  const primaryExports = primary.exports.map(encodeDescriptor);
  const primaryExportIndex = new Map(primaryExports.map((code, index) => [code, index]));
  return {
    assets: Object.fromEntries(Object.entries(assets).map(([name, asset]) => {
      const { imports, exports } = name === "primary" ? primary : validateBrowserAsset(asset);
      return [name, {
        ...asset,
        imports: imports.map((item) => {
          const code = encodeDescriptor(item);
          if (item.module !== "primary") return [item.module, code];
          return name !== "primary" && primaryExportIndex.has(code) ? primaryExportIndex.get(code) : code;
        }),
        exports: name === "primary" ? primaryExports : exports.map(encodeDescriptor),
      }];
    })),
    installer: { ...installer, groups },
  };
}

function assetNames(manifest) {
  const assets = manifest?.assets;
  if (!assets || !Object.hasOwn(assets, "primary")) throw new TypeError("Missing primary browser asset");
  const names = Object.keys(assets);
  if (names.some((name) => name !== "primary" && !/^m-[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name))) {
    throw new TypeError("Invalid split browser asset name");
  }
  return ["primary", ...names.filter((name) => name !== "primary")];
}

/** Asset keys are filename stems. Their metadata carries the resolver's numeric IDs. */
export function renderSplitBrowserAssets(manifest) {
  const properties = assetNames(manifest).map((name) => {
    const key = name === "primary" ? name : JSON.stringify(name);
    return `  ${key}: new URL("./split/${name}.wasm", import.meta.url),`;
  });
  return `{\n${properties.join("\n")}\n}`;
}

function entrySource(manifest, browserImport, splitImport) {
  for (const specifier of [browserImport, splitImport]) {
    if (!/^\.{1,2}\/[\w./-]+\.js$/.test(specifier)) throw new TypeError("Invalid browser entry specifier");
  }
  return `import { createSplitBrowserFacade } from ${JSON.stringify(splitImport)};
export * from ${JSON.stringify(browserImport)};

const assets = ${renderSplitBrowserAssets(manifest)};
const manifest = ${JSON.stringify(compactBrowserManifest(manifest))};
export const { Bash, InMemoryFs, MountableFs } = createSplitBrowserFacade(manifest, assets);
`;
}

export function validateLiteralBrowserAssets(code, manifest, browserImport = "./browser.js", splitImport = "./browser-split-loader.js") {
  if (typeof code !== "string") throw new Error("Invalid split browser asset source");
  // The generated format is canonical. Validate the whole source so a literal in a comment or
  // string cannot stand in for an asset, and extra URL expressions cannot pass the gate.
  if (code !== renderSplitBrowserAssets(manifest) && code !== entrySource(manifest, browserImport, splitImport)) {
    throw new Error("Split browser entry must preserve the complete literal asset map");
  }
}

export function renderSplitBrowserEntry(manifest, browserImport = "./browser.js", splitImport = "./browser-split-loader.js") {
  const code = entrySource(manifest, browserImport, splitImport);
  validateLiteralBrowserAssets(code, manifest, browserImport, splitImport);
  return code;
}
