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
const manifest = ${JSON.stringify(manifest)};
export const { Bash, InMemoryFs, MountableFs } = createSplitBrowserFacade(manifest, assets);
`;
}

export function validateLiteralBrowserAssets(code, manifest, browserImport = "./browser.js", splitImport = "./browser-split-loader.js") {
  if (typeof code !== "string" || /data:/i.test(code)) throw new Error("Invalid split browser asset source");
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
