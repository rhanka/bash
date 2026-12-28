import { createHash } from "node:crypto";
import { definedFunctionCount, readCoreSections, readFunctionNames } from "../wasm-sections.mjs";

function nonDebug(section) {
  const { customName } = section;
  return customName !== "name" && customName !== "external_debug_info" && customName !== "sourceMappingURL"
    && !customName?.startsWith(".debug_") && !customName?.startsWith(".zdebug_");
}

function compareSections(release, twin, releaseEnd, twinEnd) {
  for (let i = 0; i < Math.max(release.length, twin.length); i++) {
    const left = release[i];
    const right = twin[i];
    if (left && right && left.bytes.equals(right.bytes)) continue;

    let byte = 0;
    if (left && right) {
      const sharedLength = Math.min(left.bytes.length, right.bytes.length);
      while (byte < sharedLength && left.bytes[byte] === right.bytes[byte]) byte++;
    }
    const leftLocation = left ? `section ID ${left.id} at offset ${left.offset + byte}` : `end at offset ${releaseEnd}`;
    const rightLocation = right ? `section ID ${right.id} at offset ${right.offset + byte}` : `end at offset ${twinEnd}`;
    throw new Error(`non-debug mismatch: release ${leftLocation}, twin ${rightLocation}`);
  }
}

function uleb(value) {
  const bytes = [];
  do {
    const low = value & 0x7f;
    value >>>= 7;
    bytes.push(value ? low | 0x80 : low);
  } while (value);
  return Buffer.from(bytes);
}

function labelSection(labels) {
  const parts = [uleb(Object.keys(labels).length)];
  for (const [index, label] of Object.entries(labels)) {
    parts.push(uleb(Number(index)), uleb(label.length), Buffer.from(label));
  }
  const entries = Buffer.concat(parts);
  const payload = Buffer.concat([Buffer.from([4]), Buffer.from("name"), Buffer.from([1]), uleb(entries.length), entries]);
  return Buffer.concat([Buffer.from([0]), uleb(payload.length), payload]);
}

/** Recover a map keyed by final Wasm function index and a temporary labeled copy. */
export function recoverNames(releaseBytes, twinBytes) {
  const release = readCoreSections(releaseBytes);
  const twin = readCoreSections(twinBytes);
  const releaseSections = release.sections.filter(nonDebug);
  compareSections(releaseSections, twin.sections.filter(nonDebug), releaseBytes.length, twinBytes.length);

  // Core validation also checks function/code counts and section ordering. Use
  // the engine's import decoder to handle every supported import descriptor.
  const core = new WebAssembly.Module(releaseBytes);
  const imports = WebAssembly.Module.imports(core).filter(({ kind }) => kind === "function").length;
  const defined = definedFunctionCount(releaseBytes, releaseSections);
  const entries = readFunctionNames(twinBytes, twin.sections);
  for (const index of entries.keys()) {
    if (index >= imports + defined) throw new Error(`out-of-bounds function name index ${index}`);
  }

  const labels = {};
  const names = {};
  const identities = new Map();
  for (let ordinal = 0; ordinal < defined; ordinal++) {
    const index = imports + ordinal;
    const name = entries.get(index);
    if (!name) throw new Error(`missing function name for defined index ${index}`);
    if (identities.has(name)) throw new Error(`ambiguous function name ${JSON.stringify(name)} at indices ${identities.get(name)} and ${index}`);
    identities.set(name, index);
    labels[index] = `f${ordinal}`;
    names[index] = name;
  }

  const hash = createHash("sha256").update(release.header);
  for (const section of releaseSections) hash.update(section.bytes);
  const nonDebugHash = hash.digest("hex");
  const kept = release.sections.filter(({ customName }) => customName !== "name").map(({ bytes }) => bytes);
  const namedWasm = Buffer.concat([release.header, ...kept, labelSection(labels)]);
  return { namedWasm, map: { labels, names, nonDebugHash } };
}
