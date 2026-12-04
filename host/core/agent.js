import { utf8, utf8Length } from "./bytes.js";
import { dirname } from "./paths.js";

const WORK_CHUNK = 256;
const pathError = () => new TypeError("invalid agent input path");
const limitError = (limit) => new RangeError(`agent workspace: ${limit} exceeded`);

// Count UTF-8 bytes incrementally so even a rejected string is scanned within the work budget.
function textSize(text, cap, limit, charge) {
  if (text.length > cap) throw limitError(limit);
  let bytes = 0;
  for (let i = 0; i < text.length;) {
    charge(1);
    const end = Math.min(i + WORK_CHUNK, text.length);
    while (i < end) {
      const point = text.codePointAt(i++);
      if (point > 0xffff) i++;
      bytes += point < 0x80 ? 1 : point < 0x800 ? 2 : point <= 0xffff ? 3 : 4;
    }
    if (bytes > cap) throw limitError(limit);
  }
  return bytes;
}

export function snapshotAgentFiles(files, limits, headroom) {
  if (!files || typeof files !== "object" || Array.isArray(files)) throw new TypeError("invalid agent option");
  const snapshot = new Map();
  const dirs = new Set(["/input"]);
  let remaining = limits.maxFileSystemBytes;
  let work = limits.maxWorkUnits;
  const charge = (units) => {
    work -= units;
    if (work < 0) throw limitError("maxWorkUnits");
  };
  const reserve = (bytes) => {
    remaining -= bytes;
    if (remaining < 0) throw limitError("maxFileSystemBytes");
  };
  const addEntry = () => {
    if (snapshot.size + dirs.size > limits.maxTraversalEntries) throw limitError("maxTraversalEntries");
  };
  const pathCap = Math.min(limits.maxStringLength, Math.floor(headroom / 2));
  for (const path in files) {
    charge(1);
    if (!Object.hasOwn(files, path)) continue;
    const size = textSize(path, pathCap, "maxStringLength", charge);
    if (!path.startsWith("/input/") || !path.isWellFormed() || /\/\/|\/(?:\.{1,2})(?:\/|$)|\/$|\0/.test(path) ||
        dirs.has(path)) throw pathError();
    addEntry();
    reserve(size);
    if (limits.maxTraversalDepth < 1) throw limitError("maxTraversalDepth");
    let parent = path;
    let depth = 1;
    while (parent !== "/input") {
      charge(Math.ceil(parent.length / WORK_CHUNK));
      parent = dirname(parent);
      if (parent === "/input") break;
      if (++depth > limits.maxTraversalDepth) throw limitError("maxTraversalDepth");
      if (snapshot.has(parent)) throw pathError();
      if (!dirs.has(parent)) {
        // The file itself also occupies an entry when its copy is installed.
        if (snapshot.size + dirs.size >= limits.maxTraversalEntries) throw limitError("maxTraversalEntries");
        reserve(utf8Length(parent));
        dirs.add(parent);
      }
    }
    const value = files[path];
    const text = typeof value === "string";
    if (!text && !(value instanceof Uint8Array)) throw new TypeError("invalid agent option");
    const length = text ? textSize(value, remaining, "maxFileSystemBytes", charge) : value.byteLength;
    reserve(length);
    charge(Math.ceil(length / WORK_CHUNK));
    snapshot.set(path, text ? utf8(value) : new Uint8Array(value));
  }
  return snapshot;
}
