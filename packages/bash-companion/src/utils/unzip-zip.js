// ZIP central directory parser and bounded entry decoder (browser-safe, zero deps).
import { crc32, inflateRaw } from "./inflate.js";

const EOCD_SIG = 0x06054b50, CD_SIG = 0x02014b50, LFH_SIG = 0x04034b50, ZIP64_LOC_SIG = 0x07064b50;
export const MAX_RATIO = 100;
export const RATIO_MIN_BYTES = 16 * 1024;
const UTF8 = new TextDecoder("utf-8", { fatal: false });
const fail = (message, exitCode = 2) => Object.assign(new Error(message), { exitCode });

export function formatDosDate(dosDate, dosTime) {
  const p2 = (n) => String(n).padStart(2, "0");
  return `${1980 + ((dosDate >>> 9) & 0x7f)}-${p2((dosDate >>> 5) & 0x0f)}-${p2(dosDate & 0x1f)} ${p2((dosTime >>> 11) & 0x1f)}:${p2((dosTime >>> 5) & 0x3f)}`;
}

function findEocd(bytes, dv) {
  if (bytes.length < 22) return -1;
  const minPos = Math.max(0, bytes.length - 22 - 0xffff);
  for (let p = bytes.length - 22; p >= minPos; p--) {
    if (dv.getUint32(p, true) === EOCD_SIG && p + 22 + dv.getUint16(p + 20, true) === bytes.length) {
      return p;
    }
  }
  return -1;
}

/** Parses ZIP central directory records without decompressing payloads. */
export function parseZip(bytes, maxEntries) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const eocd = findEocd(bytes, dv);
  if (eocd < 0) throw Object.assign(fail("End-of-central-directory signature not found", 9), { eocdMissing: true });
  if (eocd >= 20 && dv.getUint32(eocd - 20, true) === ZIP64_LOC_SIG) {
    throw fail("ZIP64 archives are not supported", 3);
  }
  const diskNum = dv.getUint16(eocd + 4, true), cdDisk = dv.getUint16(eocd + 6, true);
  const entriesOnDisk = dv.getUint16(eocd + 8, true), totalEntries = dv.getUint16(eocd + 10, true);
  const cdSize = dv.getUint32(eocd + 12, true), cdOffset = dv.getUint32(eocd + 16, true);
  if (diskNum !== 0 || cdDisk !== 0 || entriesOnDisk !== totalEntries) throw fail("multi-disk archives are not supported", 3);
  if (totalEntries === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) throw fail("ZIP64 archives are not supported", 3);
  if (totalEntries > maxEntries) throw fail(`zip bomb limit exceeded: archive has ${totalEntries} entries (max ${maxEntries})`, 50);
  const cdEnd = cdOffset + cdSize;
  if (cdEnd > eocd) throw fail("corrupt archive: central directory out of bounds", 2);
  const entries = [];
  for (let p = cdOffset, i = 0; i < totalEntries; i++) {
    if (p + 46 > cdEnd || dv.getUint32(p, true) !== CD_SIG) throw fail("corrupt archive: invalid central directory entry", 2);
    const madeBy = dv.getUint16(p + 4, true), flags = dv.getUint16(p + 8, true), method = dv.getUint16(p + 10, true);
    const dosTime = dv.getUint16(p + 12, true), dosDate = dv.getUint16(p + 14, true), crc = dv.getUint32(p + 16, true);
    const compSize = dv.getUint32(p + 20, true), uncompSize = dv.getUint32(p + 24, true);
    const nameLen = dv.getUint16(p + 28, true), extraLen = dv.getUint16(p + 30, true), commentLen = dv.getUint16(p + 32, true);
    const diskStart = dv.getUint16(p + 34, true), extAttr = dv.getUint32(p + 38, true), localOffset = dv.getUint32(p + 42, true);
    if (diskStart !== 0) throw fail("multi-disk archives are not supported", 3);
    if (compSize === 0xffffffff || uncompSize === 0xffffffff || localOffset === 0xffffffff) throw fail("ZIP64 archives are not supported", 3);
    if (p + 46 + nameLen + extraLen + commentLen > cdEnd) throw fail("corrupt archive: truncated central directory entry", 2);
    if (flags & 1) throw fail("encrypted archives are not supported", 81);
    const name = UTF8.decode(bytes.subarray(p + 46, p + 46 + nameLen));
    const unixMode = (madeBy >>> 8) === 3 ? (extAttr >>> 16) : 0;
    entries.push({
      name, flags, method, dosDate, dosTime, crc, compSize, uncompSize, localOffset,
      isDir: name.endsWith("/"),
      isSymlink: (unixMode & 0o170000) === 0o120000,
      mode: unixMode & 0o777,
    });
    p += 46 + nameLen + extraLen + commentLen;
  }
  const cmtLen = dv.getUint16(eocd + 20, true);
  const rawCmt = cmtLen ? UTF8.decode(bytes.subarray(eocd + 22, eocd + 22 + cmtLen)).replace(/\r/g, "") : "";
  const comment = rawCmt ? (rawCmt.endsWith("\n") ? rawCmt : rawCmt + "\n") : "";
  return { entries, comment };
}

async function inflateStream(slice, maxBytes) {
  const rs = new ReadableStream({
    start(ctrl) { ctrl.enqueue(slice); ctrl.close(); },
  });
  const reader = rs.pipeThrough(new DecompressionStream("deflate-raw")).getReader();
  const chunks = [];
  let total = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel().catch(() => {});
        throw fail("zip bomb limit exceeded: entry exceeds uncompressed size cap", 50);
      }
      chunks.push(value);
    }
  } catch (e) {
    if (e?.exitCode) throw e;
    throw fail("corrupt deflate stream", 2);
  }
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) { out.set(c, off); off += c.byteLength; }
  return out;
}

function checkRatio(uncompSize, compSize, maxRatio) {
  if (compSize === 0 && uncompSize > 0) throw fail("zip bomb limit exceeded: zero compressed size", 50);
  if (uncompSize > RATIO_MIN_BYTES && uncompSize > compSize * maxRatio) {
    throw fail(`zip bomb limit exceeded: compression ratio exceeds ${maxRatio}:1`, 50);
  }
}

/** Reads, decompresses, and CRC-checks one ZIP entry within bomb limits. */
export async function readEntryData(bytes, entry, { maxEntryBytes, maxRemaining, maxRatio = MAX_RATIO }) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const off = entry.localOffset;
  if (off + 30 > bytes.length || dv.getUint32(off, true) !== LFH_SIG) {
    throw fail(`corrupt archive: invalid local header for '${entry.name}'`, 2);
  }
  if (dv.getUint16(off + 6, true) & 1) throw fail("encrypted archives are not supported", 81);
  const start = off + 30 + dv.getUint16(off + 26, true) + dv.getUint16(off + 28, true);
  if (start + entry.compSize > bytes.length) throw fail(`corrupt archive: truncated data for '${entry.name}'`, 2);
  const cap = Math.min(maxEntryBytes, maxRemaining);
  if (entry.uncompSize > cap) throw fail("zip bomb limit exceeded: entry exceeds uncompressed size cap", 50);
  checkRatio(entry.uncompSize, entry.compSize, maxRatio);
  const slice = bytes.subarray(start, start + entry.compSize);
  let data;
  if (entry.method === 0) {
    if (entry.compSize !== entry.uncompSize) throw fail(`corrupt archive: size mismatch for '${entry.name}'`, 2);
    data = slice.slice();
  } else if (entry.method === 8) {
    data = typeof DecompressionStream === "function"
      ? await inflateStream(slice, cap)
      : inflateRaw(slice, cap, entry.uncompSize);
  } else throw fail(`unsupported compression method ${entry.method} for '${entry.name}'`, 81);
  checkRatio(data.length, entry.compSize, maxRatio);
  if (data.length !== entry.uncompSize) throw fail(`corrupt archive: uncompressed size mismatch for '${entry.name}'`, 2);
  const actual = crc32(data);
  if (actual !== entry.crc) {
    const hex = (n) => (n >>> 0).toString(16).padStart(8, "0");
    throw fail(`bad CRC ${hex(actual)}  (should be ${hex(entry.crc)}) for '${entry.name}'`, 2);
  }
  return data;
}
