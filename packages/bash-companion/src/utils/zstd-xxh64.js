// XXH64 checksum (RFC 8878 content checksum uses low 32 bits LE). Pure JS, browser-safe.

const P1 = 0x9e3779b185ebca87n;
const P2 = 0xc2b2ae3d27d4eb4fn;
const P3 = 0x165667b19e3779f9n;
const P4 = 0x85ebca77c2b2ae63n;
const P5 = 0x27d4eb2f165667c5n;
const M64 = 0xffffffffffffffffn;

const rotl64 = (x, r) => ((x << r) | (x >> (64n - r))) & M64;
const round = (acc, input) => (rotl64((acc + input * P2) & M64, 31n) * P1) & M64;
const mergeRound = (acc, val) => (((acc ^ round(0n, val)) * P1) + P4) & M64;

function readU32LE(b, i) {
  return BigInt((b[i] | (b[i + 1] << 8) | (b[i + 2] << 16) | (b[i + 3] << 24)) >>> 0);
}

function readU64LE(b, i) {
  return readU32LE(b, i) | (readU32LE(b, i + 4) << 32n);
}

/** Computes 64-bit unsigned XXH64 digest as a BigInt. */
export function xxh64(bytes, seed = 0n) {
  const s = BigInt(seed) & M64;
  const len = bytes.length;
  let i = 0;
  let h;

  if (len >= 32) {
    let v1 = (s + P1 + P2) & M64;
    let v2 = (s + P2) & M64;
    let v3 = s;
    let v4 = (s - P1) & M64;
    for (; i + 32 <= len; i += 32) {
      v1 = round(v1, readU64LE(bytes, i));
      v2 = round(v2, readU64LE(bytes, i + 8));
      v3 = round(v3, readU64LE(bytes, i + 16));
      v4 = round(v4, readU64LE(bytes, i + 24));
    }
    h = (rotl64(v1, 1n) + rotl64(v2, 7n) + rotl64(v3, 12n) + rotl64(v4, 18n)) & M64;
    h = mergeRound(h, v1);
    h = mergeRound(h, v2);
    h = mergeRound(h, v3);
    h = mergeRound(h, v4);
  } else {
    h = (s + P5) & M64;
  }

  h = (h + BigInt(len)) & M64;
  for (; i + 8 <= len; i += 8) {
    h = ((rotl64(h ^ round(0n, readU64LE(bytes, i)), 27n) * P1) + P4) & M64;
  }
  for (; i + 4 <= len; i += 4) {
    h = ((rotl64(h ^ ((readU32LE(bytes, i) * P1) & M64), 23n) * P2) + P3) & M64;
  }
  for (; i < len; i++) {
    h = (rotl64(h ^ ((BigInt(bytes[i]) * P5) & M64), 11n) * P1) & M64;
  }

  h = ((h ^ (h >> 33n)) * P2) & M64;
  h = ((h ^ (h >> 29n)) * P3) & M64;
  return (h ^ (h >> 32n)) & M64;
}

/** Returns the low 32 bits of XXH64(bytes, 0) as an unsigned 32-bit number. */
export function xxh64Low32(bytes) {
  return Number(xxh64(bytes, 0n) & 0xffffffffn) >>> 0;
}
