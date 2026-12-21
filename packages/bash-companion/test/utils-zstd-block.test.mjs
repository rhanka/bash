import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { bytesToLatin1, latin1ToBytes, makeBash } from "./helpers.mjs";
import { ZSTD_MAGIC, decodeZstd } from "../src/utils/zstd-frame.js";

const u32le = (n) => [n & 0xff, (n >>> 8) & 0xff, (n >>> 16) & 0xff, (n >>> 24) & 0xff];
const bh = (last, type, size) => {
  const v = (size << 3) | (type << 1) | (last ? 1 : 0);
  return [v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff];
};
function frame(blocks, checksum = false, wd = 0x00) {
  const out = [...u32le(ZSTD_MAGIC), checksum ? 0x04 : 0x00, wd];
  for (let i = 0; i < blocks.length; i++) {
    const [type, data, size] = blocks[i];
    out.push(...bh(i === blocks.length - 1, type, size ?? data.length), ...data);
  }
  return Uint8Array.from(out);
}
function packRevBits(chunks) {
  let bits = [1];
  for (const [val, w] of chunks) for (let i = w - 1; i >= 0; i--) bits.push((val >>> i) & 1);
  const bytes = new Uint8Array(Math.ceil(bits.length / 8));
  for (let i = 0; i < bits.length; i++) {
    const p = bits.length - 1 - i;
    if (bits[i]) bytes[p >> 3] |= 1 << (p & 7);
  }
  return [...bytes];
}
function prng(seed) {
  let s = seed >>> 0;
  return () => { s = (s * 1664525 + 1013904223) >>> 0; return (s >>> 24) & 0xff; };
}
const randBuf = (n, seed = 1) => { const r = prng(seed); const b = Buffer.alloc(n); for (let i = 0; i < n; i++) b[i] = r(); return b; };
const allBytes = (reps) => { const b = Buffer.alloc(256 * reps); for (let i = 0; i < b.length; i++) b[i] = i & 0xff; return b; };
const skewBytes = (n, seed = 42) => {
  const r = prng(seed); const b = Buffer.alloc(n);
  for (let i = 0; i < n; i++) { const v = r(); b[i] = v < 180 ? (v & 7) : v; }
  return b;
};

test("decodeZstd matches host zstd at levels 1, 3, 9, 19 and --long", () => {
  const prose = Buffer.from("The quick brown fox jumps over the lazy dog. RFC 8878!\n".repeat(4000));
  const json = Buffer.from(Array.from({ length: 2000 }, (_, i) => `{"id":${i},"k":"v_${i % 13}","ok":${i % 2 === 0}}\n`).join(""));
  const mixed = Buffer.concat([allBytes(40), randBuf(30000, 7), Buffer.alloc(40000, 0x42), skewBytes(50000), prose.subarray(0, 60000)]);
  const longDist = Buffer.concat([randBuf(220000, 11), skewBytes(10000, 12), randBuf(220000, 11)]);
  const inputs = [
    ["empty", Buffer.alloc(0)],
    ["1B", Buffer.from([0x7f])],
    ["rep", Buffer.from("A".repeat(200))],
    ["all256", allBytes(800)],
    ["skew", skewBytes(150000)],
    ["prose", prose],
    ["json", json],
    ["rand-200k", randBuf(200000, 3)],
    ["mixed", mixed],
    ["long-dist", longDist],
  ];
  for (const [name, data] of inputs) {
    for (const fl of [["-1"], ["-3"], ["-9"], ["-19"], ["--long"], ["-19", "--long"]]) {
      const z = execFileSync("zstd", [...fl, "-c"], { input: data, maxBuffer: 8 * 1024 * 1024 });
      const got = decodeZstd(new Uint8Array(z));
      assert.ok(Buffer.from(got).equals(data), `${name} ${fl.join(" ")}`);
    }
  }
  const nc = execFileSync("zstd", ["--no-check", "-3", "-c"], { input: json });
  assert.ok(Buffer.from(decodeZstd(new Uint8Array(nc))).equals(json));
  const u22 = execFileSync("zstd", ["--ultra", "-22", "-c"], { input: mixed });
  assert.ok(Buffer.from(decodeZstd(new Uint8Array(u22))).equals(mixed));
});

test("zstd -d, unzstd, and zstdcat decode host-compressed files and stdin", async () => {
  const bin = Buffer.concat([allBytes(64), randBuf(5000, 9), Buffer.from("Z".repeat(20000))]);
  const text = Buffer.from("sentropic zstd line\n".repeat(10000));
  const zBin = execFileSync("zstd", ["-19", "--long", "-c"], { input: bin });
  const zText = execFileSync("zstd", ["-3", "-c"], { input: text });
  const b = makeBash({ files: { "bin.zst": new Uint8Array(zBin), "t.zst": new Uint8Array(zText) } });
  const rCat = await b.exec("zstdcat bin.zst");
  assert.equal(rCat.exitCode, 0);
  assert.deepEqual(latin1ToBytes(rCat.stdout), new Uint8Array(bin));
  assert.equal((await b.exec("zstd -t bin.zst t.zst")).exitCode, 0);
  assert.equal((await b.exec("unzstd t.zst")).exitCode, 0);
  assert.equal((await b.exec("cat t")).stdout, text.toString("utf8"));
  const rIn = await b.exec("zstd -d", { stdin: bytesToLatin1(new Uint8Array(zBin)), stdinKind: "bytes" });
  assert.equal(rIn.exitCode, 0);
  assert.deepEqual(latin1ToBytes(rIn.stdout), new Uint8Array(bin));
});

test("synthetic compressed blocks cover RLE literals, direct Huffman, RLE FSE, repeat offsets, and raw+comp", () => {
  // RLE literals (type 1, sizeFmt 0, len 5 -> (5<<3)|1 = 0x29), 0 sequences.
  assert.deepEqual([...decodeZstd(frame([[2, [0x29, 0x58, 0x00]]]))], [0x58, 0x58, 0x58, 0x58, 0x58]);

  // Direct Huffman weights [1,1,2] -> 0:00, 1:01, 2:1; 1-stream decoding [0,1,2,0].
  const hStream = packRevBits([[0b00, 2], [0b01, 2], [0b1, 1], [0b00, 2]]);
  const hComp = [129, 0x11, ...hStream];
  const hHdr = 2 | (0 << 2) | (4 << 4) | (hComp.length << 14);
  const hBlock = [hHdr & 0xff, (hHdr >>> 8) & 0xff, (hHdr >>> 16) & 0xff, ...hComp, 0x00];
  assert.deepEqual([...decodeZstd(frame([[2, hBlock]]))], [0, 1, 2, 0]);

  // Mixed raw block "abcd" + compressed block: RLE LL=0, OF=0 (ofVal=1), ML=1 (len 4).
  // Seq 1: ll=0, ofVal=1 -> rep[1]=4 (swaps rep0=4, rep1=1), ml=4 -> "abcdabcd".
  // Seq 2: ll=0, ofVal=1 -> rep[1]=1 (swaps back), ml=4 -> "abcdabcddddd".
  const cBlk = [0x00, 0x02, 0x54, 0, 0, 1, ...packRevBits([])];
  assert.equal(Buffer.from(decodeZstd(frame([[0, [97, 98, 99, 100]], [2, cBlk]]))).toString(), "abcdabcddddd");

  // Overlapping match via raw "xy" + RLE seq: ll=0, ofVal=5 (code 2 + extra 1 => offset 2), ml=5 -> "xyxyxyx".
  const ovBlk = [0x00, 0x01, 0x54, 0, 2, 2, ...packRevBits([[1, 2]])];
  assert.equal(Buffer.from(decodeZstd(frame([[0, [120, 121]], [2, ovBlk]]))).toString(), "xyxyxyx");
});

test("corrupt compressed streams and limits fail cleanly", () => {
  // Treeless literals without previous Huffman table (litType=3, sizeFmt=0, regen=4, comp=1).
  const tlHdr = 3 | (4 << 4) | (1 << 14);
  assert.throws(() => decodeZstd(frame([[2, [tlHdr & 0xff, (tlHdr >>> 8) & 0xff, tlHdr >>> 16, 0x01, 0x00]]])), /treeless/);
  // Repeat FSE table without previous table (mode = 0xc0).
  assert.throws(() => decodeZstd(frame([[2, [0x00, 0x01, 0xc0, 0x01]]])), /repeat FSE/);
  // Reserved mode bits (mode = 0x01).
  assert.throws(() => decodeZstd(frame([[2, [0x00, 0x01, 0x01, 0x01]]])), /reserved/);
  // Trailing byte after numSeq=0.
  assert.throws(() => decodeZstd(frame([[2, [0x00, 0x00, 0x99]]])), /trailing/);
  // Match offset out of window (raw "ab" + offset=4).
  assert.throws(() => decodeZstd(frame([[0, [97, 98]], [2, [0x00, 0x01, 0x54, 0, 0, 0, ...packRevBits([])]]])), /window/);
  // Invalid repeat offset (rep[0]-1 === 0): ll=0, ofVal=3 (code 1, extra 1).
  assert.throws(() => decodeZstd(frame([[0, [97, 98]], [2, [0x00, 0x01, 0x54, 0, 1, 0, ...packRevBits([[1, 1]])]]])), /repeat offset/);
  // Huffman 4-stream too short (regenSize=5, sizeFmt=1, compSize=12).
  const s5 = 2 | (1 << 2) | (5 << 4) | (12 << 14);
  assert.throws(() => decodeZstd(frame([[2, [s5 & 0xff, (s5 >>> 8) & 0xff, s5 >>> 16, 129, 0x11, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 0]]])), /too short/);
  // Host compressed frame: truncation, flipped byte, output cap, window cap.
  const z = execFileSync("zstd", ["-3", "-c"], { input: Buffer.from("repeat me! ".repeat(500)) });
  assert.throws(() => decodeZstd(new Uint8Array(z.subarray(0, z.length - 5))), /truncated|checksum/);
  const flipped = new Uint8Array(z);
  flipped[flipped.length - 6] ^= 0xff;
  assert.throws(() => decodeZstd(flipped));
  assert.throws(() => decodeZstd(new Uint8Array(z), { maxOutput: 100 }), /limit/);
  const zLong = execFileSync("zstd", ["--long", "-c"], { input: Buffer.from("long frame data ".repeat(200)) });
  assert.throws(() => decodeZstd(new Uint8Array(zLong), { maxWindow: 1024 }), /window/);
});