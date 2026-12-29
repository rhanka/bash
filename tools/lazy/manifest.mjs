import { validateEntry } from "../../host/lazy/verify.js";
import { sha256 } from "../lib.mjs";
import { loadGroups } from "./groups.mjs";

function compare(left, right) {
  return left < right ? -1 : Number(left > right);
}

function descriptors(values, imported) {
  return values.map(({ module, name, kind }) => imported ? { module, name, kind } : { name, kind })
    .sort((left, right) => compare(JSON.stringify(left), JSON.stringify(right)));
}

/** Bind the exact audited asset bytes and installation plan into the same build ID. */
export function createSplitManifest(audit, { urls, abiRevision }) {
  const { groups } = loadGroups();
  const names = ["primary", ...groups.map(({ name }) => name)];
  const assets = new Map(audit.map((asset) => [asset.name, asset]));
  if (audit.length !== names.length || names.some((name) => !assets.has(name))) {
    throw new Error("expected exactly one audited asset per pilot module");
  }
  if (!urls || Reflect.ownKeys(urls).length !== names.length || names.some((name) => !Object.hasOwn(urls, name))) {
    throw new Error("expected one literal URL per pilot module");
  }
  const metadata = names.map((name, id) => {
    const { byteLength, sha256, imports, exports, patchRanges } = assets.get(name);
    const dependencies = id === 0 ? [] : groups[id - 1].dependsOn.map((family) => names.indexOf(family)).sort((a, b) => a - b);
    return {
      id, url: urls[name], byteLength, sha256, dependencies, abiRevision,
      imports: descriptors(imports, true), exports: descriptors(exports, false), patchRanges,
    };
  });
  const buildId = sha256(JSON.stringify(metadata));
  const entries = {};
  const patchRanges = {};
  for (const { patchRanges: patches, ...entry } of metadata) {
    entries[entry.id] = validateEntry({ ...entry, buildId });
    patchRanges[entry.id] = Object.freeze(patches.map(({ table, start, count }) => Object.freeze({ table, start, count })));
  }
  return Object.freeze({ buildId, entries: Object.freeze(entries), patchRanges: Object.freeze(patchRanges) });
}
