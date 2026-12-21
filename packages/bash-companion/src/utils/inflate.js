// Pure-JS IEEE 802.3 CRC-32 and RFC 1951 deflate-raw inflater (browser-safe, zero deps).

const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
  CRC_TABLE[i] = c >>> 0;
}

/** Computes unsigned IEEE 802.3 CRC-32 over a Uint8Array. */
export function crc32(bytes) {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

const LEN_BASE = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const CL_ORDER = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const MAX_BITS = 15;
const fail = (msg, exitCode = 2) => Object.assign(new Error(msg), { exitCode });

function buildTree(lengths, start, count) {
  const counts = new Int32Array(MAX_BITS + 1);
  for (let i = 0; i < count; i++) counts[lengths[start + i]]++;
  if (counts[0] === count) return { counts, symbols: new Int32Array(0) };
  let left = 1;
  for (let len = 1; len <= MAX_BITS; len++) {
    left = (left << 1) - counts[len];
    if (left < 0) throw fail("corrupt deflate stream: oversubscribed Huffman tree");
  }
  const offsets = new Int32Array(MAX_BITS + 1);
  for (let len = 1; len < MAX_BITS; len++) offsets[len + 1] = offsets[len] + counts[len];
  const symbols = new Int32Array(count);
  for (let sym = 0; sym < count; sym++) {
    const len = lengths[start + sym];
    if (len !== 0) symbols[offsets[len]++] = sym;
  }
  return { counts, symbols };
}

const FIXED_LIT = (() => {
  const lens = new Uint8Array(288);
  lens.fill(8, 0, 144).fill(9, 144, 256).fill(7, 256, 280).fill(8, 280, 288);
  return buildTree(lens, 0, 288);
})();
const FIXED_DIST = buildTree(new Uint8Array(32).fill(5), 0, 32);

/** Inflates RFC 1951 raw deflate with strict maxBytes cap (exitCode 2 corrupt, 50 limit). */
export function inflateRaw(src, maxBytes, sizeHint = 0) {
  let pos = 0, bitBuf = 0, bitCnt = 0, outLen = 0;
  let out = new Uint8Array(Math.min(Math.max(sizeHint || 256, 64), Math.max(maxBytes, 64), 65536));
  const ensureOut = (extra) => {
    const need = outLen + extra;
    if (need > maxBytes) throw fail("zip bomb limit exceeded: entry exceeds uncompressed size cap", 50);
    if (need <= out.length) return;
    let cap = out.length || 64;
    while (cap < need) cap = Math.min(cap * 2, maxBytes);
    const next = new Uint8Array(cap);
    next.set(out.subarray(0, outLen));
    out = next;
  };
  const bits = (n) => {
    while (bitCnt < n) {
      if (pos >= src.length) throw fail("corrupt deflate stream: unexpected EOF");
      bitBuf |= src[pos++] << bitCnt;
      bitCnt += 8;
    }
    const v = bitBuf & ((1 << n) - 1);
    bitBuf >>>= n;
    bitCnt -= n;
    return v;
  };
  const decode = (tree) => {
    let code = 0, first = 0, index = 0;
    for (let len = 1; len <= MAX_BITS; len++) {
      if (bitCnt === 0) {
        if (pos >= src.length) throw fail("corrupt deflate stream: unexpected EOF");
        bitBuf = src[pos++];
        bitCnt = 8;
      }
      code |= bitBuf & 1;
      bitBuf >>>= 1;
      bitCnt--;
      const count = tree.counts[len];
      if (code - count < first) return tree.symbols[index + (code - first)];
      index += count;
      first = (first + count) << 1;
      code <<= 1;
    }
    throw fail("corrupt deflate stream: invalid Huffman code");
  };
  const readDynamic = () => {
    const hlit = bits(5) + 257, hdist = bits(5) + 1, hclen = bits(4) + 4;
    if (hlit > 286 || hdist > 30) throw fail("corrupt deflate stream: invalid Huffman table size");
    const clLens = new Uint8Array(19);
    for (let i = 0; i < hclen; i++) clLens[CL_ORDER[i]] = bits(3);
    const clTree = buildTree(clLens, 0, 19);
    const total = hlit + hdist, lens = new Uint8Array(total);
    for (let i = 0; i < total; ) {
      const sym = decode(clTree);
      if (sym < 16) { lens[i++] = sym; continue; }
      let val = 0, rep = 0;
      if (sym === 16) {
        if (i === 0) throw fail("corrupt deflate stream: invalid repeat code");
        val = lens[i - 1]; rep = 3 + bits(2);
      } else rep = sym === 17 ? 3 + bits(3) : 11 + bits(7);
      if (i + rep > total) throw fail("corrupt deflate stream: Huffman length overflow");
      lens.fill(val, i, i + rep);
      i += rep;
    }
    return [buildTree(lens, 0, hlit), buildTree(lens, hlit, hdist)];
  };

  for (let last = 0; !last; ) {
    last = bits(1);
    const type = bits(2);
    if (type === 0) {
      bitBuf = bitCnt = 0;
      if (pos + 4 > src.length) throw fail("corrupt deflate stream: truncated stored block");
      const len = src[pos] | (src[pos + 1] << 8), nlen = src[pos + 2] | (src[pos + 3] << 8);
      pos += 4;
      if ((len ^ nlen) !== 0xffff || pos + len > src.length) throw fail("corrupt deflate stream: invalid stored block length");
      ensureOut(len); out.set(src.subarray(pos, pos + len), outLen); pos += len; outLen += len;
      continue;
    }
    if (type === 3) throw fail("corrupt deflate stream: reserved block type");
    const [litTree, distTree] = type === 2 ? readDynamic() : [FIXED_LIT, FIXED_DIST];
    for (;;) {
      const sym = decode(litTree);
      if (sym < 256) { ensureOut(1); out[outLen++] = sym; continue; }
      if (sym === 256) break;
      const li = sym - 257;
      if (li >= LEN_BASE.length) throw fail("corrupt deflate stream: invalid length symbol");
      const length = LEN_BASE[li] + (LEN_EXTRA[li] ? bits(LEN_EXTRA[li]) : 0);
      const di = decode(distTree);
      if (di >= DIST_BASE.length) throw fail("corrupt deflate stream: invalid distance symbol");
      const dist = DIST_BASE[di] + (DIST_EXTRA[di] ? bits(DIST_EXTRA[di]) : 0);
      if (dist === 0 || dist > outLen) throw fail("corrupt deflate stream: invalid back-reference");
      ensureOut(length);
      for (let k = 0; k < length; k++) out[outLen] = out[outLen - dist], outLen++;
    }
  }
  return out.subarray(0, outLen);
}
