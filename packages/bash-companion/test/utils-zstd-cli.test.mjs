import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { bytesToLatin1, latin1ToBytes, makeBash } from "./helpers.mjs";
import { ZSTD_MAGIC, decodeZstd } from "../src/utils/zstd-frame.js";
import { xxh64Low32 } from "../src/utils/zstd-xxh64.js";

const u32le = (n) => [n & 0xff, (n >>> 8) & 0xff, (n >>> 16) & 0xff, (n >>> 24) & 0xff];
const bh = (last, type, size) => { const v = (size << 3) | (type << 1) | (last ? 1 : 0); return [v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff]; };
function frameRaw(data, checksum = true) {
  const out = [...u32le(ZSTD_MAGIC), checksum ? 0x04 : 0x00, 0x00, ...bh(1, 0, data.length), ...data];
  if (checksum) out.push(...u32le(xxh64Low32(Uint8Array.from(data))));
  return Uint8Array.from(out);
}
function frameRle(byte, size) {
  const raw = new Uint8Array(size).fill(byte);
  return Uint8Array.from([...u32le(ZSTD_MAGIC), 0x04, 0x00, ...bh(1, 1, size), byte, ...u32le(xxh64Low32(raw))]);
}
const skip = (p) => Uint8Array.from([...u32le(0x184d2a53), ...u32le(p.length), ...p]);

test("zstd rejects compression before any side effect", async () => {
  const b = makeBash({ files: { "keep.txt": "untouched" } });
  for (const cmd of ["zstd keep.txt", "zstd -3 keep.txt", "zstd --fast keep.txt", "zstd --rm keep.txt", "zstd -o out.zst keep.txt", "zstd"]) {
    const r = await b.exec(cmd, { stdin: "abc" });
    assert.equal(r.exitCode, 1, cmd);
    assert.match(r.stderr, /compression is not supported/, cmd);
  }
  assert.equal((await b.exec("cat keep.txt")).stdout, "untouched");
  assert.equal((await b.exec("test ! -e keep.txt.zst && test ! -e out.zst")).exitCode, 0);
});

test("zstd -d, unzstd, zstdcat handle flags, overwrite, --rm, -t, -q, and binary bytes", async () => {
  const payload = Uint8Array.from([0, 1, 0x7f, 0x80, 0xff, 0x0a]);
  const z = frameRaw(payload);
  const b = makeBash({ files: { "a.zst": z, "b.zst": frameRle(0x5a, 10), "exist.zst": z, "exist": "old", "bad.bin": z, "corrupt.zst": Uint8Array.from([1, 2, 3, 4]) } });
  // stdin -> stdout binary preservation
  const s = await b.exec("zstd -d", { stdin: bytesToLatin1(z), stdinKind: "bytes" });
  assert.equal(s.exitCode, 0);
  assert.deepEqual(latin1ToBytes(s.stdout), payload);
  assert.deepEqual(latin1ToBytes((await b.exec("zstdcat a.zst")).stdout), payload);
  // default -k keeps input, -o writes/concatenates, refuses overwrite without -f, -t/-c ignore --rm, --rm only on success
  for (const [cmd, code, cat, check] of [
    ["unzstd a.zst", 0, "a", (r) => assert.deepEqual(latin1ToBytes(r.stdout), payload)],
    ["test -e a.zst", 0],
    ["zstd -d exist.zst", 1, "exist", (r) => assert.equal(r.stdout, "old")],
    ["zstd -df exist.zst", 0, "exist", (r) => assert.deepEqual(latin1ToBytes(r.stdout), payload)],
    ["zstd -d -o combo.bin a.zst b.zst", 0, "combo.bin", (r) => assert.equal(r.stdout.length, payload.length + 10)],
    ["zstd -t --rm a.zst", 0], ["test -e a.zst", 0],
    ["zstd -dc --rm a.zst > /dev/null", 0], ["test -e a.zst", 0],
    ["zstd -d --rm -o r.out b.zst", 0], ["test ! -e b.zst", 0],
    ["zstd -d --rm corrupt.zst", 1], ["test -e corrupt.zst", 0],
    ["zstd -dq bad.bin", 1], ["zstd -d missing.zst", 1], ["zstd -Z", 1], ["zstd -d -o", 1],
  ]) {
    assert.equal((await b.exec(cmd)).exitCode, code, cmd);
    if (cat) check(await b.exec(`cat ${cat}`));
  }
});

test("zstd CLI enforces output cap and interoperates with host zstd", async () => {
  const bLim = makeBash({ files: { "bomb.zst": frameRle(0x41, 1024) }, executionLimits: { maxOutputSize: 128 } });
  const rLim = await bLim.exec("zstdcat bomb.zst");
  assert.equal(rLim.exitCode, 1);
  assert.match(rLim.stderr, /limit/);
  // Host zstd -> our decoder (raw frames produced by host at multiple levels)
  const b = makeBash();
  for (const input of [Buffer.alloc(0), Buffer.from("ab"), Buffer.from("Sentropic")]) {
    for (const lvl of ["-1", "-3", "-9"]) {
      const hostZ = execFileSync("zstd", [lvl, "-c"], { input });
      assert.deepEqual(decodeZstd(new Uint8Array(hostZ)), new Uint8Array(input));
      const r = await b.exec("zstdcat", { stdin: bytesToLatin1(new Uint8Array(hostZ)), stdinKind: "bytes" });
      assert.equal(r.exitCode, 0);
      assert.deepEqual(latin1ToBytes(r.stdout), new Uint8Array(input));
    }
  }
  // Our raw + RLE + skippable multi-frame -> host zstd -d -c
  const rleData = new Uint8Array(512).fill(0x5a);
  const rawData = Buffer.from("multi-frame");
  const ours = Uint8Array.from([...skip([1, 2, 3]), ...frameRaw(rawData), ...frameRle(0x5a, 512)]);
  const hostOut = execFileSync("zstd", ["-d", "-c"], { input: ours });
  assert.deepEqual(new Uint8Array(hostOut), Uint8Array.from([...rawData, ...rleData]));
  const uIn = Buffer.from("0123456789abcdef"); // --ultra -22 emits wd=0x88 (128 MiB)
  const uZ = execFileSync("zstd", ["--ultra", "-22", "-c"], { input: uIn });
  assert.equal(uZ[5], 0x88);
  assert.deepEqual(latin1ToBytes((await b.exec("zstdcat", { stdin: bytesToLatin1(new Uint8Array(uZ)), stdinKind: "bytes" })).stdout), new Uint8Array(uIn));
  // Compressed block from host zstd decodes byte-for-byte (PR 10b)
  const compIn = Buffer.from("A".repeat(200));
  const compZ = execFileSync("zstd", ["-1", "-c"], { input: compIn });
  assert.deepEqual(decodeZstd(new Uint8Array(compZ)), new Uint8Array(compIn));
});
