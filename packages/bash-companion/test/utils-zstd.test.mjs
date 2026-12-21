import { test } from "node:test";
import assert from "node:assert/strict";
import { ReverseBitReader } from "../src/utils/zstd-bits.js";
import {
  PREDEF_LL_LOG, PREDEF_LL_NORM, PREDEF_ML_LOG, PREDEF_ML_NORM, PREDEF_OF_LOG, PREDEF_OF_NORM,
  buildFseTable, decodeFseInterleaved, readNCount,
} from "../src/utils/zstd-fse.js";
import { buildHuffmanTable, decodeHuffman1Stream, decodeHuffman4Streams, readHuffmanWeights } from "../src/utils/zstd-huff.js";
import { ZSTD_MAGIC, decodeZstd, parseFrameHeader } from "../src/utils/zstd-frame.js";
import { xxh64, xxh64Low32 } from "../src/utils/zstd-xxh64.js";

function u32le(n) { return [n & 0xff, (n >>> 8) & 0xff, (n >>> 16) & 0xff, (n >>> 24) & 0xff]; }
function blockHdr(last, type, size) {
  const v = (size << 3) | (type << 1) | (last ? 1 : 0);
  return [v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff];
}
function makeFrame(blocks, opts = {}) {
  const checksum = opts.checksum ?? true;
  const wd = opts.wd ?? 0x00; // 1 KiB window unless overridden
  const single = opts.single ?? false;
  const dictId = opts.dictId ?? 0;
  const fcs = opts.fcs ?? null;
  const fcsFlag = fcs === null ? 0 : fcs <= 255 && single ? 0 : fcs <= 65791 ? 1 : 2;
  const dictFlag = dictId === 0 ? 0 : 1;
  const fhd = (fcsFlag << 6) | (single ? 0x20 : 0) | (checksum ? 0x04 : 0) | dictFlag;
  const out = [...u32le(ZSTD_MAGIC), fhd];
  if (!single) out.push(wd);
  if (dictFlag) out.push(dictId & 0xff);
  if (single && fcsFlag === 0) out.push(fcs ?? 0);
  else if (fcsFlag === 1) { const v = fcs - 256; out.push(v & 0xff, (v >>> 8) & 0xff); }
  else if (fcsFlag === 2) out.push(...u32le(fcs));
  const raw = [];
  for (let i = 0; i < blocks.length; i++) {
    const b = blocks[i];
    out.push(...blockHdr(i === blocks.length - 1, b.type, b.size));
    if (b.type === 0) { out.push(...b.data); raw.push(...b.data); }
    else if (b.type === 1) { out.push(b.byte); for (let k = 0; k < b.size; k++) raw.push(b.byte); }
    else if (b.data) out.push(...b.data);
  }
  if (checksum) out.push(...u32le(opts.badChecksum ? 0xdeadbeef : xxh64Low32(Uint8Array.from(raw))));
  return Uint8Array.from(out);
}
function skippableFrame(payload, slot = 0) {
  return Uint8Array.from([...u32le(0x184d2a50 + slot), ...u32le(payload.length), ...payload]);
}
function packRevBits(chunks) {
  // Packs MSB-first bit chunks [value, width] into a reverse bitstream with trailing sentinel 1.
  let bits = [];
  for (const [val, w] of chunks) for (let i = w - 1; i >= 0; i--) bits.push((val >>> i) & 1);
  bits = [1, ...bits]; // sentinel at MSB
  const bytes = new Uint8Array(Math.ceil(bits.length / 8));
  for (let i = 0; i < bits.length; i++) {
    const pos = bits.length - 1 - i;
    if (bits[i]) bytes[pos >> 3] |= 1 << (pos & 7);
  }
  return bytes;
}

test("xxh64 matches reference vectors and host zstd checksums", () => {
  assert.equal(xxh64(new Uint8Array(0)), 0xef46db3751d8e999n);
  assert.equal(xxh64Low32(new Uint8Array(0)), 0x51d8e999);
  assert.equal(xxh64Low32(new TextEncoder().encode("ab")), 0x92d04a61);
  assert.equal(xxh64(new TextEncoder().encode("0123456789abcdefghijklmnopqrstuvwxyz"), 0n), 0x69196c1b3af0bff9n);
  assert.equal(xxh64Low32(new TextEncoder().encode("A".repeat(40) + "B".repeat(30) + "C".repeat(29))), 0x39c1fcef);
});

test("ReverseBitReader reads backward across byte boundaries and checks sentinels", () => {
  const br = new ReverseBitReader(Uint8Array.from([0xab, 0xcd]), 0, 2);
  assert.equal(br.peekBits(4), 0b1001);
  assert.equal(br.readBits(4), 0b1001);
  assert.equal(br.readBits(3), 0b101);
  assert.equal(br.readBits(8), 0xab);
  assert.equal(br.atEnd(), true);
  assert.equal(br.readBits(2), 0);
  assert.equal(br.overread, 2);
  assert.throws(() => new ReverseBitReader(new Uint8Array(0), 0, 0), /empty/);
  assert.throws(() => new ReverseBitReader(Uint8Array.from([0x01, 0x00]), 0, 2), /sentinel/);
});

test("predefined RFC 8878 FSE tables build and readNCount handles equal probabilities", () => {
  assert.equal(buildFseTable(PREDEF_LL_NORM, PREDEF_LL_NORM.length - 1, PREDEF_LL_LOG).tableSize, 64);
  assert.equal(buildFseTable(PREDEF_ML_NORM, PREDEF_ML_NORM.length - 1, PREDEF_ML_LOG).tableSize, 64);
  assert.equal(buildFseTable(PREDEF_OF_NORM, PREDEF_OF_NORM.length - 1, PREDEF_OF_LOG).tableSize, 32);
  // accLog=5 (0b0000); sym0=16 (val=17 < max=30 => 5b at bit 4); remaining=17 => th=16, nb=5, max=14; sym1=16 (val=17+14=31 => 5b at bit 9).
  const ncBits = (0) | (17 << 4) | (31 << 9);
  const src = Uint8Array.from([ncBits & 0xff, (ncBits >>> 8) & 0xff, (ncBits >>> 16) & 0xff]);
  const nc = readNCount(src, 0, src.length, 4, 6);
  assert.equal(nc.accLog, 5);
  assert.deepEqual([...nc.norm.subarray(0, 2)], [16, 16]);
  const tbl = buildFseTable(nc.norm, nc.maxSym, nc.accLog);
  // Verify interleaved FSE decode yields expected symbol sequence for 2 states starting at 0, 1.
  const stream = packRevBits([[0, 5], [1, 5], [0, 1], [0, 1]]);
  const out = new Uint8Array(2);
  assert.equal(decodeFseInterleaved(tbl, stream, 0, stream.length, out), 2);
  assert.throws(() => readNCount(Uint8Array.from([0x0f]), 0, 1, 10, 6), /exceeds/);
});

test("Huffman direct weights build canonical tables and decode 1-stream and 4-stream", () => {
  // Symbols 0->w1(00,2b), 1->w1(01,2b), derived 2->w2(1,1b). Direct header: 127 + 2 = 129.
  const hdr = Uint8Array.from([129, 0x11]);
  const { weights, count, nextPos } = readHuffmanWeights(hdr, 0, hdr.length);
  assert.equal(count, 2);
  assert.equal(nextPos, 2);
  const tbl = buildHuffmanTable(weights, count);
  assert.equal(tbl.maxBits, 2);
  // Decode symbols [0, 1, 2, 0] -> codes [00, 01, 1, 00].
  const s1 = packRevBits([[0b00, 2], [0b01, 2], [0b1, 1], [0b00, 2]]);
  const out1 = new Uint8Array(4);
  decodeHuffman1Stream(tbl, s1, 0, s1.length, out1, 0, 4);
  assert.deepEqual([...out1], [0, 1, 2, 0]);
  // 4-stream with 4 bytes [0, 1, 2, 0] (1 symbol per stream).
  const c0 = packRevBits([[0b00, 2]]), c1 = packRevBits([[0b01, 2]]), c2 = packRevBits([[0b1, 1]]), c3 = packRevBits([[0b00, 2]]);
  const jt = Uint8Array.from([c0.length, 0, c1.length, 0, c2.length, 0, ...c0, ...c1, ...c2, ...c3]);
  const out4 = new Uint8Array(4);
  decodeHuffman4Streams(tbl, jt, 0, jt.length, out4, 0, 4);
  assert.deepEqual([...out4], [0, 1, 2, 0]);
  assert.throws(() => buildHuffmanTable(Uint8Array.from([1, 1, 1, 1, 1]), 5), /sum|exceeds/);
  assert.throws(() => readHuffmanWeights(new Uint8Array(0), 0, 0), /truncated/);
});

test("decodeZstd handles raw, RLE, skippable, multi-frame, errors, and bomb caps", () => {
  const f1 = makeFrame([{ type: 0, size: 3, data: [1, 2, 3] }, { type: 1, size: 5, byte: 0x41 }], { single: true, fcs: 8 });
  const skip = skippableFrame([9, 8, 7, 6], 5);
  const f2 = makeFrame([{ type: 0, size: 2, data: [0, 0xff] }], { checksum: false });
  const all = Uint8Array.from([...skip, ...f1, ...skippableFrame([]), ...f2]);
  assert.deepEqual([...decodeZstd(all)], [1, 2, 3, 65, 65, 65, 65, 65, 0, 0xff]);
  assert.throws(() => decodeZstd(new Uint8Array(0)), /unsupported format/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 0, size: 1, data: [1] }], { badChecksum: true })), /checksum/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 0, size: 1, data: [1] }], { single: true, fcs: 2 })), /content size/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 2, size: 1, data: [0] }], { checksum: false })), /truncated sequence/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 3, size: 0 }], { checksum: false })), /reserved/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 0, size: 1, data: [1] }], { dictId: 7 })), /dictionaries/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 1, size: 4096, byte: 0 }], { checksum: false }), { maxOutput: 100 }), /limit/);
  assert.throws(() => decodeZstd(makeFrame([{ type: 0, size: 1, data: [1] }], { wd: 0xf8, checksum: false }), { maxWindow: 1024 }), /window/);
  assert.throws(() => decodeZstd(f1.subarray(0, f1.length - 1)), /truncated/);
});

test("window cap matches host zstd 128 MiB default (B1)", () => {
  assert.equal(parseFrameHeader(Uint8Array.from([0x04, 0x88]), 0, 2).windowSize, 128 * 1024 * 1024);
  assert.throws(() => parseFrameHeader(Uint8Array.from([0x04, 0x89]), 0, 2), /window/);
  assert.equal(parseFrameHeader(Uint8Array.from([0xa0, 0x80, 0x96, 0x98, 0x00]), 0, 5).windowSize, 10_000_000);
});
test("unused frame header bit 4 is ignored, reserved bit 3 rejected", () => {
  const f = makeFrame([{ type: 0, size: 1, data: [0x41] }]); f[4] |= 0x10;
  assert.deepEqual([...decodeZstd(f)], [0x41]);
  f[4] |= 0x08; assert.throws(() => decodeZstd(f), /reserved/);
});
