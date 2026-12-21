// RFC 8878 frame parser and raw/RLE block decoder (PR 10a). Pure JS, browser-safe.
import { xxh64Low32 } from "./zstd-xxh64.js";

export const ZSTD_MAGIC = 0xfd2fb528;
export const SKIPPABLE_MAGIC_BASE = 0x184d2a50;
export const SKIPPABLE_MAGIC_MASK = 0xfffffff0;
export const MAX_BLOCK_SIZE = 128 * 1024;
export const DEFAULT_MAX_OUTPUT = 64 * 1024 * 1024;
export const DEFAULT_MAX_WINDOW = 8 * 1024 * 1024;

export class ZstdError extends Error {
  constructor(message, kind = "corrupt") {
    super(message);
    this.kind = kind;
  }
}

const u32le = (b, i) => (b[i] | (b[i + 1] << 8) | (b[i + 2] << 16) | (b[i + 3] << 24)) >>> 0;
const u16le = (b, i) => b[i] | (b[i + 1] << 8);
const DICT_ID_SIZES = [0, 1, 2, 4];

/** Parses an RFC 8878 frame header starting right after the 4-byte magic. */
export function parseFrameHeader(src, start, end, maxWindow = DEFAULT_MAX_WINDOW, maxOutput = DEFAULT_MAX_OUTPUT) {
  if (start >= end) throw new ZstdError("truncated frame header");
  let pos = start;
  const fhd = src[pos++];
  const fcsFlag = (fhd >>> 6) & 3;
  const singleSegment = ((fhd >>> 5) & 1) === 1;
  if (((fhd >>> 3) & 1) !== 0) throw new ZstdError("reserved frame header bit set");
  if (((fhd >>> 4) & 1) !== 0) throw new ZstdError("unused frame header bit set");
  const hasChecksum = ((fhd >>> 2) & 1) === 1;
  const dictIdSize = DICT_ID_SIZES[fhd & 3];

  let windowSize = 0;
  if (!singleSegment) {
    if (pos >= end) throw new ZstdError("truncated window descriptor");
    const wd = src[pos++];
    const base = 2 ** (10 + (wd >>> 3));
    windowSize = base + (base / 8) * (wd & 7);
    if (windowSize > maxWindow) {
      throw new ZstdError(`window size ${windowSize} exceeds limit ${maxWindow}`, "limit");
    }
  }

  if (pos + dictIdSize > end) throw new ZstdError("truncated dictionary id");
  let dictId = 0;
  for (let i = 0; i < dictIdSize; i++) dictId = (dictId | (src[pos++] << (i * 8))) >>> 0;
  if (dictId !== 0) throw new ZstdError("dictionaries are not supported", "unsupported");

  const fcsSize = fcsFlag === 0 ? (singleSegment ? 1 : 0) : (1 << fcsFlag);
  if (pos + fcsSize > end) throw new ZstdError("truncated frame content size");
  let contentSize = null;
  if (fcsSize === 1) contentSize = BigInt(src[pos]);
  else if (fcsSize === 2) contentSize = BigInt(u16le(src, pos) + 256);
  else if (fcsSize === 4) contentSize = BigInt(u32le(src, pos));
  else if (fcsSize === 8) contentSize = BigInt(u32le(src, pos)) | (BigInt(u32le(src, pos + 4)) << 32n);
  pos += fcsSize;

  if (contentSize !== null && contentSize > BigInt(maxOutput)) {
    throw new ZstdError(`frame content size exceeds limit ${maxOutput}`, "limit");
  }
  if (singleSegment && contentSize > BigInt(maxWindow)) {
    throw new ZstdError(`single-segment size exceeds window limit ${maxWindow}`, "limit");
  }
  if (singleSegment) windowSize = Number(contentSize);
  return { windowSize, hasChecksum, dictId, contentSize, singleSegment, nextPos: pos };
}

function concatChunks(chunks, totalLen) {
  const out = new Uint8Array(totalLen);
  let off = 0;
  for (const c of chunks) {
    out.set(c, off);
    off += c.length;
  }
  return out;
}

/**
 * Decodes one or more RFC 8878 frames (raw and RLE blocks plus skippable frames).
 * Compressed blocks throw `ZstdError` with `kind === "unsupported"` (PR 10b).
 */
export function decodeZstd(src, opts = {}) {
  const maxOutput = opts.maxOutput ?? DEFAULT_MAX_OUTPUT;
  const maxWindow = opts.maxWindow ?? DEFAULT_MAX_WINDOW;
  if (src.length === 0) throw new ZstdError("unsupported format", "format");
  const allChunks = [];
  let totalBytes = 0;
  let pos = 0;

  while (pos < src.length) {
    if (pos + 4 > src.length) throw new ZstdError("truncated frame magic");
    const magic = u32le(src, pos);
    pos += 4;
    if ((magic & SKIPPABLE_MAGIC_MASK) >>> 0 === SKIPPABLE_MAGIC_BASE) {
      if (pos + 4 > src.length) throw new ZstdError("truncated skippable frame");
      const skipSize = u32le(src, pos);
      pos += 4;
      if (pos + skipSize > src.length) throw new ZstdError("truncated skippable frame payload");
      pos += skipSize;
      continue;
    }
    if (magic !== ZSTD_MAGIC) throw new ZstdError("unsupported format", "format");
    const hdr = parseFrameHeader(src, pos, src.length, maxWindow, maxOutput - totalBytes);
    pos = hdr.nextPos;
    const frameChunks = [];
    let frameBytes = 0;
    let last = 0;
    while (!last) {
      if (pos + 3 > src.length) throw new ZstdError("truncated block header");
      const bh = src[pos] | (src[pos + 1] << 8) | (src[pos + 2] << 16);
      pos += 3;
      last = bh & 1;
      const btype = (bh >>> 1) & 3;
      const bsize = bh >>> 3;
      if (bsize > MAX_BLOCK_SIZE) throw new ZstdError("block size exceeds 128 KiB");
      if (btype === 3) throw new ZstdError("reserved block type");
      if (btype === 2) throw new ZstdError("compressed blocks are not yet supported (PR 10b)", "unsupported");
      if (totalBytes + frameBytes + bsize > maxOutput) {
        throw new ZstdError(`decompressed size exceeds limit ${maxOutput}`, "limit");
      }
      if (btype === 0) {
        if (pos + bsize > src.length) throw new ZstdError("truncated raw block");
        frameChunks.push(src.subarray(pos, pos + bsize));
        pos += bsize;
      } else {
        if (pos + 1 > src.length) throw new ZstdError("truncated RLE block");
        frameChunks.push(new Uint8Array(bsize).fill(src[pos++]));
      }
      frameBytes += bsize;
    }
    if (hdr.contentSize !== null && BigInt(frameBytes) !== hdr.contentSize) {
      throw new ZstdError("content size mismatch");
    }
    const frameOut = concatChunks(frameChunks, frameBytes);
    if (hdr.hasChecksum) {
      if (pos + 4 > src.length) throw new ZstdError("truncated content checksum");
      const expected = u32le(src, pos);
      pos += 4;
      if (xxh64Low32(frameOut) !== expected) throw new ZstdError("checksum mismatch");
    }
    allChunks.push(frameOut);
    totalBytes += frameBytes;
  }
  return concatChunks(allChunks, totalBytes);
}
