// RFC 8878 Huffman weights, table builder, and 1/4-stream decoders. Pure JS, browser-safe.
import { ReverseBitReader, highestBit } from "./zstd-bits.js";
import { buildFseTable, decodeFseInterleaved, readNCount } from "./zstd-fse.js";

const MAX_HUFF_BITS = 11;
const MAX_WEIGHTS = 255;

/**
 * Reads Huffman symbol weights (direct 4-bit or FSE-compressed) per RFC 8878 section 4.2.1.1.
 * Returns `{ weights, count, nextPos }` where `weights` holds the explicit weights (0..count-1).
 */
export function readHuffmanWeights(src, start, end) {
  if (start >= end) throw new Error("truncated Huffman header");
  const hdr = src[start];
  const weights = new Uint8Array(MAX_WEIGHTS + 1);
  if (hdr >= 128) {
    const count = hdr - 127;
    const nBytes = (count + 1) >> 1;
    if (start + 1 + nBytes > end) throw new Error("truncated direct Huffman weights");
    for (let i = 0; i < count; i++) {
      const byte = src[start + 1 + (i >> 1)];
      weights[i] = (i & 1) === 0 ? byte >> 4 : byte & 0xf;
    }
    return { weights, count, nextPos: start + 1 + nBytes };
  }
  const fseEnd = start + 1 + hdr;
  if (hdr === 0 || fseEnd > end) throw new Error("truncated FSE Huffman weights");
  const nc = readNCount(src, start + 1, fseEnd, 12, 6);
  const fse = buildFseTable(nc.norm, nc.maxSym, nc.accLog);
  const count = decodeFseInterleaved(fse, src, nc.nextPos, fseEnd, weights.subarray(0, MAX_WEIGHTS));
  return { weights, count, nextPos: fseEnd };
}

/**
 * Builds a flat canonical Huffman decoding table from explicit weights (RFC 8878 section 4.2.1.2).
 * Each `entries[i]` packs `(symbol << 4) | nbBits`.
 */
export function buildHuffmanTable(weights, count) {
  if (count === 0 || count > MAX_WEIGHTS) throw new Error("invalid Huffman symbol count");
  let sum = 0;
  for (let i = 0; i < count; i++) {
    const w = weights[i];
    if (w > MAX_HUFF_BITS) throw new Error("Huffman weight exceeds maximum");
    if (w > 0) sum += 1 << (w - 1);
  }
  if (sum === 0) throw new Error("empty Huffman weight sum");
  const maxBits = highestBit(sum) + 1;
  if (maxBits > MAX_HUFF_BITS) throw new Error(`Huffman maxBits ${maxBits} exceeds ${MAX_HUFF_BITS}`);
  const left = (1 << maxBits) - sum;
  if (left === 0 || (left & (left - 1)) !== 0) throw new Error("corrupt Huffman weight sum");
  weights[count] = highestBit(left) + 1;
  const totalSyms = count + 1;

  const entries = new Uint16Array(1 << maxBits);
  let pos = 0;
  for (let w = 1; w <= maxBits; w++) {
    const nb = maxBits + 1 - w;
    const span = 1 << (w - 1);
    for (let s = 0; s < totalSyms; s++) {
      if (weights[s] !== w) continue;
      const val = (s << 4) | nb;
      entries.fill(val, pos, pos + span);
      pos += span;
    }
  }
  if (pos !== entries.length) throw new Error("incomplete Huffman table");
  return { maxBits, entries };
}

/** Decodes a single Huffman-coded stream of `outLen` symbols into `out[outStart..]`. */
export function decodeHuffman1Stream(table, src, start, end, out, outStart, outLen) {
  const br = new ReverseBitReader(src, start, end);
  const { maxBits, entries } = table;
  for (let i = 0; i < outLen; i++) {
    const entry = entries[br.peekBits(maxBits)];
    br.consume(entry & 0xf);
    if (br.overread > 0) throw new Error("Huffman bitstream overread");
    out[outStart + i] = entry >> 4;
  }
  if (br.bitsLeft() !== 0) throw new Error("trailing bits in Huffman stream");
}

/** Decodes a 4-stream Huffman block (RFC 8878 section 4.2.2) into `out[outStart..]`. */
export function decodeHuffman4Streams(table, src, start, end, out, outStart, outLen) {
  if (start + 6 > end) throw new Error("truncated Huffman 4-stream jump table");
  const s1 = src[start] | (src[start + 1] << 8);
  const s2 = src[start + 2] | (src[start + 3] << 8);
  const s3 = src[start + 4] | (src[start + 5] << 8);
  const p1 = start + 6;
  const p2 = p1 + s1;
  const p3 = p2 + s2;
  const p4 = p3 + s3;
  if (p4 >= end) throw new Error("corrupt Huffman 4-stream jump table");
  const chunk = (outLen + 3) >> 2;
  if (outLen < 4 || outLen - chunk * 3 < 0) throw new Error("Huffman 4-stream output too short");
  decodeHuffman1Stream(table, src, p1, p2, out, outStart, chunk);
  decodeHuffman1Stream(table, src, p2, p3, out, outStart + chunk, chunk);
  decodeHuffman1Stream(table, src, p3, p4, out, outStart + chunk * 2, chunk);
  decodeHuffman1Stream(table, src, p4, end, out, outStart + chunk * 3, outLen - chunk * 3);
}
