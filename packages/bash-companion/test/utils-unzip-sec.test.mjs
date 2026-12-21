import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { deflateRawSync } from "node:zlib";
import { makeBash } from "./helpers.mjs";
import { crc32 } from "../src/utils/inflate.js";

const TMP_BASE = new URL("../../../tmp", import.meta.url).pathname;

function buildZip(entries, opts = {}) {
  const enc = new TextEncoder();
  const locals = [], cds = [];
  let off = 0;
  for (const e of entries) {
    const name = enc.encode(e.name);
    const raw = e.data instanceof Uint8Array ? e.data : enc.encode(e.data ?? "");
    const method = e.method ?? 0;
    const comp = e.comp ?? (method === 8 ? new Uint8Array(deflateRawSync(raw)) : raw);
    const crc = e.crc ?? crc32(raw);
    const uncompSize = e.uncompSize ?? raw.length;
    const flags = e.flags ?? 0;
    const madeBy = e.madeBy ?? (3 << 8);
    const extAttr = e.extAttr ?? 0;
    const lfh = new Uint8Array(30 + name.length + comp.length);
    const lv = new DataView(lfh.buffer);
    lv.setUint32(0, 0x04034b50, true); lv.setUint16(4, 20, true); lv.setUint16(6, flags, true);
    lv.setUint16(8, method, true); lv.setUint32(14, crc, true); lv.setUint32(18, comp.length, true);
    lv.setUint32(22, uncompSize, true); lv.setUint16(26, name.length, true);
    lfh.set(name, 30); lfh.set(comp, 30 + name.length);
    locals.push(lfh);
    const cd = new Uint8Array(46 + name.length);
    const cv = new DataView(cd.buffer);
    cv.setUint32(0, 0x02014b50, true); cv.setUint16(4, madeBy, true); cv.setUint16(6, 20, true);
    cv.setUint16(8, flags, true); cv.setUint16(10, method, true); cv.setUint32(16, crc, true);
    cv.setUint32(20, comp.length, true); cv.setUint32(24, uncompSize, true);
    cv.setUint16(28, name.length, true); cv.setUint16(34, e.diskStart ?? 0, true);
    cv.setUint32(38, extAttr, true); cv.setUint32(42, off, true);
    cd.set(name, 46);
    cds.push(cd);
    off += lfh.length;
  }
  const cdSize = cds.reduce((s, c) => s + c.length, 0);
  const eocd = new Uint8Array(22);
  const ev = new DataView(eocd.buffer);
  ev.setUint32(0, 0x06054b50, true);
  ev.setUint16(4, opts.diskNum ?? 0, true);
  ev.setUint16(6, opts.cdDisk ?? 0, true);
  ev.setUint16(8, opts.entriesOnDisk ?? entries.length, true);
  ev.setUint16(10, opts.totalEntries ?? entries.length, true);
  ev.setUint32(12, cdSize, true);
  ev.setUint32(16, opts.cdOffset ?? off, true);
  const total = off + cdSize + 22;
  const out = new Uint8Array(total);
  let p = 0;
  for (const part of [...locals, ...cds, eocd]) { out.set(part, p); p += part.length; }
  return out;
}

test("unzip rejects Zip Slip paths and archive symlinks", async () => {
  for (const bad of ["../escape.txt", "sub/../../escape.txt", "/etc/passwd", "a\\b.txt", "C:evil.txt"]) {
    const b = makeBash({ files: { "evil.zip": buildZip([{ name: bad, data: "pwn" }]) } });
    const r = await b.exec("unzip -d out evil.zip");
    assert.equal(r.exitCode, 2, bad);
    assert.match(r.stderr, /unsafe archive path rejected/, bad);
  }
  const sym = buildZip([{ name: "lnk", data: "/etc/passwd", extAttr: (0o120777 << 16) >>> 0 }]);
  const b2 = makeBash({ files: { "sym.zip": sym } });
  const r2 = await b2.exec("unzip -d out sym.zip");
  assert.equal(r2.exitCode, 2);
  assert.match(r2.stderr, /refusing symlink entry/);
});

test("unzip refuses extracting through existing symlinks inside or at -d", async () => {
  const b = makeBash({ files: { "ok.zip": buildZip([{ name: "sub/pwn.txt", data: "bad" }]), "f.zip": buildZip([{ name: "a.txt", data: "bad" }]) } });
  await b.exec("mkdir -p outside out && ln -s ../outside out/sub && ln -s ../outside/v out/a.txt && printf safe > outside/v");
  const r1 = await b.exec("unzip -d out ok.zip");
  assert.equal(r1.exitCode, 2);
  assert.match(r1.stderr, /refusing to extract through symlink/);
  assert.equal((await b.exec("test -e outside/pwn.txt")).exitCode, 1);
  const r2 = await b.exec("unzip -o -d out f.zip");
  assert.equal(r2.exitCode, 2);
  assert.match(r2.stderr, /refusing to extract through symlink/);
  assert.equal((await b.exec("cat outside/v")).stdout, "safe");
  await b.exec("ln -s outside symdest");
  const r3 = await b.exec("unzip -d symdest f.zip");
  assert.equal(r3.exitCode, 2);
  assert.match(r3.stderr, /refusing to extract into symlink/);
});

test("unzip enforces zip-bomb entry, total, count, compressed, and ratio caps", async () => {
  const zeros = new Uint8Array(64 * 1024);
  const bomb = buildZip([{ name: "z.bin", data: zeros, method: 8 }]);
  const b1 = makeBash({ files: { "bomb.zip": bomb } });
  const rRatio = await b1.exec("unzip -d out bomb.zip");
  assert.equal(rRatio.exitCode, 50);
  assert.match(rRatio.stderr, /compression ratio/);
  const small = buildZip([{ name: "a.txt", data: "x".repeat(120) }, { name: "b.txt", data: "y".repeat(120) }]);
  const bEntry = makeBash({ files: { "s.zip": small }, executionLimits: { maxArchiveEntryBytes: 100 } });
  assert.equal((await bEntry.exec("unzip -d out s.zip")).exitCode, 50);
  const bTotal = makeBash({ files: { "s.zip": small }, executionLimits: { maxArchiveBytes: 200 } });
  assert.equal((await bTotal.exec("unzip -d out s.zip")).exitCode, 50);
  const bCount = makeBash({ files: { "s.zip": small }, executionLimits: { maxArchiveEntries: 1 } });
  assert.equal((await bCount.exec("unzip -d out s.zip")).exitCode, 50);
  const bComp = makeBash({ files: { "s.zip": small }, executionLimits: { maxArchiveCompressedBytes: 50 } });
  assert.equal((await bComp.exec("unzip -d out s.zip")).exitCode, 50);
});

test("unzip refuses encrypted, multi-disk, unsupported, corrupt, missing, and bad-CRC archives", async (t) => {
  mkdirSync(TMP_BASE, { recursive: true });
  const dir = mkdtempSync(join(TMP_BASE, "unzip-enc-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "s.txt"), "secret\n");
  execFileSync("zip", ["-q", "-P", "pw", join(dir, "enc.zip"), "s.txt"], { cwd: dir });
  const encZip = new Uint8Array(readFileSync(join(dir, "enc.zip")));
  const b = makeBash({
    files: {
      "enc.zip": encZip,
      "badcrc.zip": buildZip([{ name: "a.txt", data: "hello", crc: 0xdeadbeef }]),
      "multi.zip": buildZip([{ name: "a.txt", data: "hi" }], { diskNum: 1 }),
      "method99.zip": buildZip([{ name: "a.txt", data: "hi", method: 99 }]),
      "notzip.zip": "not a zip archive",
    },
  });
  assert.equal((await b.exec("unzip enc.zip")).exitCode, 81);
  assert.match((await b.exec("unzip enc.zip")).stderr, /encrypted/);
  const rCrc = await b.exec("unzip -d out badcrc.zip");
  assert.equal(rCrc.exitCode, 2);
  assert.match(rCrc.stderr, /bad CRC 3610a686  \(should be deadbeef\)/);
  const rCrcPipe = await b.exec("unzip -p badcrc.zip");
  assert.equal(rCrcPipe.exitCode, 2);
  assert.equal(rCrcPipe.stdout, "");
  assert.match(rCrcPipe.stderr, /bad CRC 3610a686  \(should be deadbeef\)/);
  assert.equal((await b.exec("unzip multi.zip")).exitCode, 3);
  assert.equal((await b.exec("unzip method99.zip")).exitCode, 81);
  assert.equal((await b.exec("unzip notzip.zip")).exitCode, 9);
  assert.equal((await b.exec("unzip missing.zip")).exitCode, 9);
  assert.equal((await b.exec("unzip -Y badcrc.zip")).exitCode, 10);
  assert.equal((await b.exec("unzip -d")).exitCode, 10);
  assert.equal((await b.exec("unzip")).exitCode, 0);
});
