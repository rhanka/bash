// RFC 8878 compressed block decoder: literals section (raw/RLE/Huffman) + sequences.
import { buildHuffmanTable, decodeHuffman1Stream, decodeHuffman4Streams, readHuffmanWeights } from "./zstd-huff.js";
import { decodeSequences } from "./zstd-seq.js";

const MAX_BLOCK_SIZE = 128 * 1024;
const fail = (msg, kind = "corrupt") => { const e = new Error(msg); e.kind = kind; throw e; };

/** Creates per-frame state persisted across blocks (Huffman, FSE tables, repeat offsets). */
export const createBlockState = () => ({
  huffTable: null,
  llTable: null,
  ofTable: null,
  mlTable: null,
  rep: [1, 4, 8],
});

function decodeLiterals(src, start, end, state) {
  if (start >= end) fail("truncated literals header");
  const lh0 = src[start];
  const litType = lh0 & 3;
  const sizeFmt = (lh0 >>> 2) & 3;

  if (litType === 0 || litType === 1) {
    let hdrLen, regenSize;
    if (sizeFmt === 0 || sizeFmt === 2) {
      hdrLen = 1; regenSize = lh0 >>> 3;
    } else if (sizeFmt === 1) {
      if (start + 2 > end) fail("truncated literals header");
      hdrLen = 2; regenSize = (lh0 >>> 4) | (src[start + 1] << 4);
    } else {
      if (start + 3 > end) fail("truncated literals header");
      hdrLen = 3; regenSize = (lh0 >>> 4) | (src[start + 1] << 4) | (src[start + 2] << 12);
    }
    if (regenSize > MAX_BLOCK_SIZE) fail("literals size exceeds 128 KiB");
    const p = start + hdrLen;
    if (litType === 0) {
      if (p + regenSize > end) fail("truncated raw literals");
      return { lits: src.subarray(p, p + regenSize), nextPos: p + regenSize };
    }
    if (p + 1 > end) fail("truncated RLE literal byte");
    return { lits: new Uint8Array(regenSize).fill(src[p]), nextPos: p + 1 };
  }

  let hdrLen, regenSize, compSize;
  const nStreams = sizeFmt === 0 ? 1 : 4;
  if (sizeFmt <= 1) {
    if (start + 3 > end) fail("truncated compressed literals header");
    const v = lh0 | (src[start + 1] << 8) | (src[start + 2] << 16);
    hdrLen = 3; regenSize = (v >>> 4) & 0x3ff; compSize = (v >>> 14) & 0x3ff;
  } else if (sizeFmt === 2) {
    if (start + 4 > end) fail("truncated compressed literals header");
    const v = (lh0 | (src[start + 1] << 8) | (src[start + 2] << 16) | (src[start + 3] << 24)) >>> 0;
    hdrLen = 4; regenSize = (v >>> 4) & 0x3fff; compSize = (v >>> 18) & 0x3fff;
  } else {
    if (start + 5 > end) fail("truncated compressed literals header");
    const v = (lh0 | (src[start + 1] << 8) | (src[start + 2] << 16) | (src[start + 3] << 24)) >>> 0;
    hdrLen = 5; regenSize = (v >>> 4) & 0x3ffff; compSize = ((v >>> 22) | (src[start + 4] << 10)) & 0x3ffff;
  }
  if (regenSize > MAX_BLOCK_SIZE) fail("literals size exceeds 128 KiB");
  const p = start + hdrLen;
  const compEnd = p + compSize;
  if (compEnd > end) fail("truncated compressed literals payload");

  let streamStart = p;
  if (litType === 2) {
    const { weights, count, nextPos } = readHuffmanWeights(src, p, compEnd);
    state.huffTable = buildHuffmanTable(weights, count);
    streamStart = nextPos;
  } else if (!state.huffTable) {
    fail("treeless literals without previous Huffman table");
  }

  const lits = new Uint8Array(regenSize);
  if (nStreams === 1) decodeHuffman1Stream(state.huffTable, src, streamStart, compEnd, lits, 0, regenSize);
  else decodeHuffman4Streams(state.huffTable, src, streamStart, compEnd, lits, 0, regenSize);
  return { lits, nextPos: compEnd };
}

/** Decodes one RFC 8878 compressed block into `frame` (respecting `windowSize` and `blockCap`). */
export function decodeCompressedBlock(src, start, end, state, frame, windowSize, blockCap, limitKind) {
  const { lits, nextPos } = decodeLiterals(src, start, end, state);
  decodeSequences(src, nextPos, end, state, lits, frame, windowSize, blockCap, limitKind);
}