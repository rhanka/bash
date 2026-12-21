// RFC 8878 FSE normalized count reader, decode table builder, and predefined tables.
import { ReverseBitReader, highestBit } from "./zstd-bits.js";

/**
 * Reads an FSE normalized probability table header (RFC 8878 section 4.1.1).
 * Returns `{ norm, accLog, maxSym, nextPos }`.
 */
export function readNCount(src, start, end, maxSymbol, maxAccLog) {
  if (start >= end) throw new Error("truncated FSE header");
  let pos = start;
  let bitBuf = 0;
  let bitCount = 0;
  const ensure = (n) => {
    while (bitCount < n && pos < end) {
      bitBuf = (bitBuf | (src[pos++] << bitCount)) >>> 0;
      bitCount += 8;
    }
  };
  ensure(4);
  const accLog = (bitBuf & 0xf) + 5;
  if (accLog > maxAccLog) throw new Error(`FSE accuracy log ${accLog} exceeds max ${maxAccLog}`);
  bitBuf >>>= 4;
  bitCount -= 4;

  const norm = new Int16Array(maxSymbol + 1);
  let remaining = (1 << accLog) + 1;
  let threshold = 1 << accLog;
  let nbBits = accLog + 1;
  let sym = 0;

  while (remaining > 1 && sym <= maxSymbol) {
    ensure(nbBits);
    const max = 2 * threshold - 1 - remaining;
    let count;
    if ((bitBuf & (threshold - 1)) < max) {
      count = bitBuf & (threshold - 1);
      bitBuf >>>= nbBits - 1;
      bitCount -= nbBits - 1;
    } else {
      count = bitBuf & ((threshold << 1) - 1);
      if (count >= threshold) count -= max;
      bitBuf >>>= nbBits;
      bitCount -= nbBits;
    }
    if (bitCount < 0) throw new Error("truncated FSE distribution table");
    count -= 1;
    remaining -= count < 0 ? 1 : count;
    norm[sym++] = count;

    if (count === 0) {
      let rep;
      do {
        ensure(2);
        if (bitCount < 2) throw new Error("truncated FSE zero run");
        rep = bitBuf & 3;
        bitBuf >>>= 2;
        bitCount -= 2;
        sym += rep;
      } while (rep === 3 && sym <= maxSymbol);
      if (sym > maxSymbol + 1) throw new Error("FSE symbol count overflow");
    }
    if (remaining < 1) throw new Error("corrupt FSE remaining probability");
    while (remaining < threshold) { nbBits -= 1; threshold >>= 1; }
  }
  if (remaining !== 1) throw new Error("FSE table probabilities do not sum to table size");
  return { norm, accLog, maxSym: sym - 1, nextPos: pos - (bitCount >> 3) };
}

/** Builds an FSE decoding table from normalized counts (RFC 8878 section 4.1.1). */
export function buildFseTable(norm, maxSym, accLog) {
  const tableSize = 1 << accLog;
  const mask = tableSize - 1;
  const symbol = new Uint8Array(tableSize);
  const numBits = new Uint8Array(tableSize);
  const baseline = new Uint16Array(tableSize);
  const symNext = new Uint16Array(maxSym + 1);
  let high = tableSize - 1;

  for (let s = 0; s <= maxSym; s++) {
    const c = norm[s];
    if (c === -1) {
      symbol[high] = s;
      numBits[high] = accLog;
      baseline[high] = 0;
      high--;
      symNext[s] = 1;
    } else if (c > 0) {
      symNext[s] = c;
    }
  }

  const step = (tableSize >>> 1) + (tableSize >>> 3) + 3;
  let pos = 0;
  for (let s = 0; s <= maxSym; s++) {
    for (let i = 0; i < norm[s]; i++) {
      symbol[pos] = s;
      do { pos = (pos + step) & mask; } while (pos > high);
    }
  }
  if (pos !== 0) throw new Error("corrupt FSE table spread");

  for (let i = 0; i <= high; i++) {
    const s = symbol[i];
    const next = symNext[s]++;
    const nb = accLog - highestBit(next);
    numBits[i] = nb;
    baseline[i] = (next << nb) - tableSize;
  }
  return { accLog, tableSize, symbol, numBits, baseline };
}

/** Decodes a 2-state interleaved FSE symbol stream (RFC 8878 section 4.2.1.1). */
export function decodeFseInterleaved(table, src, start, end, out) {
  const br = new ReverseBitReader(src, start, end);
  let s1 = br.readBits(table.accLog);
  let s2 = br.readBits(table.accLog);
  let n = 0;
  while (n < out.length) {
    out[n++] = table.symbol[s1];
    s1 = table.baseline[s1] + br.readBits(table.numBits[s1]);
    if (br.overread > 0) {
      if (n < out.length) out[n++] = table.symbol[s2];
      break;
    }
    if (n >= out.length) break;
    out[n++] = table.symbol[s2];
    s2 = table.baseline[s2] + br.readBits(table.numBits[s2]);
    if (br.overread > 0) {
      if (n < out.length) out[n++] = table.symbol[s1];
      break;
    }
  }
  if (n < out.length && !br.atEnd()) throw new Error("corrupt FSE interleaved stream");
  return n;
}

// Predefined RFC 8878 section 3.1.1.3.2.2 FSE distributions.
export const PREDEF_LL_LOG = 6;
export const PREDEF_ML_LOG = 6;
export const PREDEF_OF_LOG = 5;
export const PREDEF_LL_NORM = Int16Array.from([
  4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1,
  -1, -1, -1, -1,
]);
export const PREDEF_ML_NORM = Int16Array.from([
  1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
  1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
]);
export const PREDEF_OF_NORM = Int16Array.from([
  1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1,
]);
