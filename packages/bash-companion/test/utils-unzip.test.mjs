import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { deflateRawSync } from "node:zlib";
import { makeBash, latin1ToBytes } from "./helpers.mjs";
import { inflateRaw } from "../src/utils/inflate.js";

const TMP_BASE = new URL("../../../tmp", import.meta.url).pathname;
const qArg = (s) => (/^[A-Za-z0-9_./-]+$/.test(s) ? s : `'${s}'`);
async function cmpHost(b, cwd, env, args) {
  const r = await b.exec(["unzip", ...args].map(qArg).join(" "));
  const h = spawnSync("unzip", args, { cwd, env, encoding: "utf8" });
  assert.equal(r.exitCode, h.status, args.join(" "));
  assert.equal(r.stdout, h.stdout, `stdout: ${args.join(" ")}`);
  assert.equal(r.stderr, h.stderr, `stderr: ${args.join(" ")}`);
}

function buildFixture(t) {
  mkdirSync(TMP_BASE, { recursive: true });
  const dir = mkdtempSync(join(TMP_BASE, "unzip-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const src = join(dir, "src");
  mkdirSync(join(src, "sub"), { recursive: true });
  const bin = Uint8Array.from({ length: 256 }, (_, i) => i);
  const bigText = "alpha beta gamma delta\n".repeat(40);
  const stamp = new Date(Date.UTC(2026, 0, 1, 12, 0, 0));
  const put = (rel, data) => { const p = join(src, rel); writeFileSync(p, data); utimesSync(p, stamp, stamp); };
  put("a.txt", "hello\n");
  put("sub/b.txt", bigText);
  put("sub/bin.dat", bin);
  put("skip.log", "ignored\n");
  const zipPath = join(dir, "sample.zip");
  const env = { ...process.env, TZ: "UTC" };
  execFileSync("zip", ["-q", "-X", "-0", zipPath, "a.txt"], { cwd: src, env });
  execFileSync("zip", ["-q", "-X", "-9", zipPath, "sub/b.txt", "sub/bin.dat", "skip.log"], { cwd: src, env });
  const host = (...args) => execFileSync("unzip", args, { env, encoding: "utf8" });
  const hostBuf = (...args) => execFileSync("unzip", args, { env });
  return { dir, zipPath, zipBytes: new Uint8Array(readFileSync(zipPath)), bin, bigText, host, hostBuf, env };
}

test("unzip -l, -q, and -t match host unzip on deterministic store+deflate archive", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: { "sample.zip": f.zipBytes } });
  const list = await b.exec("unzip -l sample.zip");
  assert.equal(list.exitCode, 0);
  assert.equal(list.stdout, f.host("-l", f.zipPath).replace(f.zipPath, "sample.zip"));
  const qlist = await b.exec("unzip -lq sample.zip");
  assert.equal(qlist.exitCode, 0);
  assert.equal(qlist.stdout, f.host("-lq", f.zipPath));
  const tst = await b.exec("unzip -t sample.zip");
  assert.equal(tst.exitCode, 0);
  assert.match(tst.stdout, /testing: a\.txt\s+OK/);
  assert.match(tst.stdout, /testing: sub\/b\.txt\s+OK/);
  assert.match(tst.stdout, /No errors detected in compressed data of sample\.zip\./);
  const noMatch = await b.exec("unzip -l sample.zip '*.none'");
  assert.equal(noMatch.exitCode, 11);
  assert.match(noMatch.stdout, /0 files\n$/);
});

test("unzip -p preserves arbitrary binary bytes matching host unzip -p", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: { "sample.zip": f.zipBytes } });
  const r = await b.exec("unzip -p sample.zip sub/bin.dat");
  assert.equal(r.exitCode, 0); assert.equal(r.stderr, ""); assert.equal(r.stdoutKind, "bytes");
  assert.deepEqual(latin1ToBytes(r.stdout), new Uint8Array(f.hostBuf("-p", f.zipPath, "sub/bin.dat")));
  assert.deepEqual(latin1ToBytes(r.stdout), f.bin);
});

test("unzip extracts store+deflate, supports -d, -j, -q, -x, globs, and .zip fallback", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: { "sample.zip": f.zipBytes } });
  const r1 = await b.exec("unzip -d out sample.zip");
  assert.equal(r1.exitCode, 0);
  assert.match(r1.stdout, /extracting: out\/a\.txt/);
  assert.match(r1.stdout, /inflating: out\/sub\/b\.txt/);
  assert.equal((await b.exec("cat out/a.txt")).stdout, "hello\n");
  assert.equal((await b.exec("cat out/sub/b.txt")).stdout, f.bigText);
  assert.deepEqual(await b.fs.readFileBuffer("/home/user/out/sub/bin.dat"), f.bin);
  assert.equal((await b.exec("unzip -p sample.zip a.txt | wc -c")).stdout.trim(), "6");
  // -j flattens paths and -x excludes patterns; .zip suffix fallback works.
  const r2 = await b.exec("unzip -jq sample 'sub/*' -x '*.dat' -d flat");
  assert.equal(r2.exitCode, 0);
  assert.equal(r2.stdout, "");
  assert.equal((await b.exec("ls flat")).stdout, "b.txt\n");
  assert.equal((await b.exec("unzip -p sample '*.log'")).stdout, "ignored\n");
  assert.equal((await b.exec("unzip -p sample '?.txt'")).stdout, "hello\n");
  assert.equal((await b.exec("unzip -p sample '[a-z].txt'")).stdout, "hello\n");
  assert.equal((await b.exec("unzip sample.zip '*.missing'")).exitCode, 11);
});

test("unzip -o overwrites, -n skips silently, and default warns without overwriting", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: { "sample.zip": f.zipBytes, "a.txt": "old\n" } });
  const rDef = await b.exec("unzip -q sample.zip a.txt");
  assert.equal(rDef.exitCode, 1); assert.match(rDef.stderr, /exists; use -o to overwrite or -n to skip/);
  assert.equal((await b.exec("cat a.txt")).stdout, "old\n");
  const rNever = await b.exec("unzip -qn sample.zip a.txt");
  assert.equal(rNever.exitCode, 0); assert.equal(rNever.stderr, ""); assert.equal((await b.exec("cat a.txt")).stdout, "old\n");
  const rOver = await b.exec("unzip -qo sample.zip a.txt");
  assert.equal(rOver.exitCode, 0); assert.equal((await b.exec("cat a.txt")).stdout, "hello\n");
});

test("pure-JS inflateRaw handles stored, fixed, and dynamic deflate blocks and enforces cap", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: { "sample.zip": f.zipBytes } });
  const prev = globalThis.DecompressionStream;
  try {
    globalThis.DecompressionStream = undefined;
    assert.equal((await b.exec("unzip -p sample.zip sub/b.txt")).stdout, f.bigText);
  } finally {
    globalThis.DecompressionStream = prev;
  }
  const enc = new TextEncoder();
  for (const data of [new Uint8Array(0), enc.encode("hi"), enc.encode("The quick brown fox jumps over the lazy dog. ".repeat(30)), Uint8Array.from({ length: 1024 }, (_, i) => (i * 37) & 0xff)]) {
    assert.deepEqual(inflateRaw(new Uint8Array(deflateRawSync(data)), Math.max(data.length, 16)), data);
  }
  assert.throws(() => inflateRaw(new Uint8Array(deflateRawSync(new Uint8Array(5000).fill(0x41))), 100), (e) => e.exitCode === 50);
  assert.throws(() => inflateRaw(new Uint8Array([0xff, 0xff]), 100), (e) => e.exitCode === 2);
});

test("unzip matches host UnZip 6.00 logs, -t/-tq summaries, and error paths byte-for-byte", async (t) => {
  const f = buildFixture(t);
  const dirZip = join(f.dir, "withdir.zip");
  const src = join(f.dir, "src");
  execFileSync("zip", ["-q", "-X", "-0", dirZip, "sub/", "a.txt"], { cwd: src, env: f.env });
  execFileSync("zip", ["-q", "-X", "-9", dirZip, "sub/b.txt"], { cwd: src, env: f.env });
  writeFileSync(join(f.dir, "not.zip"), "not a zip");
  mkdirSync(join(f.dir, "adir.zip"));
  const b = makeBash({ files: { "sample.zip": f.zipBytes, "withdir.zip": new Uint8Array(readFileSync(dirZip)), "not.zip": "not a zip" } });
  await b.exec("mkdir adir.zip");
  for (const args of [
    ["-d", "o1", "sample.zip"], ["-d", "o2", "withdir.zip"], ["-n", "-d", "o1", "sample.zip", "a.txt"], ["-o", "-d", "o1", "sample.zip", "a.txt"],
    ["-t", "sample.zip"], ["-t", "sample.zip", "a.txt"], ["-t", "withdir.zip", "sub/", "a.txt"], ["-t", "sample.zip", "-x", "a.txt"],
    ["-tq", "sample.zip"], ["-tq", "sample.zip", "a.txt"], ["-t", "sample.zip", "*.none"], ["-tq", "sample.zip", "*.none"], ["-t", "sample.zip", "-x", "*"],
    ["-d", "o1", "sample.zip", "*.none"], ["-qd", "o1", "sample.zip", "*.none"], ["-d", "o3", "sample.zip", "a.txt", "*.none"], ["-d", "o3", "sample.zip", "-x", "*"],
    ["-p", "sample.zip", "*.none"], ["-l", "sample.zip", "*.none"], ["-lq", "sample.zip", "*.none"],
    ["nope.zip"], ["adir.zip"], ["-x", "nope"], ["-d"], ["-d", "o4", "not.zip"], ["-q", "not.zip"], ["-t", "not.zip"], ["-p", "not.zip"], ["-l", "sample.zip", "[]a]"],
  ]) await cmpHost(b, f.dir, f.env, args);
});

test("unzip B1: empty archive matches host warning and exit 1 in all modes", async (t) => {
  const f = buildFixture(t);
  const eocd = new Uint8Array(22);
  new DataView(eocd.buffer).setUint32(0, 0x06054b50, true);
  writeFileSync(join(f.dir, "empty.zip"), eocd);
  const b = makeBash({ files: { "empty.zip": eocd } });
  for (const args of [["-l", "empty.zip"], ["-lq", "empty.zip"], ["-t", "empty.zip"], ["-tq", "empty.zip"], ["-p", "empty.zip"], ["-pq", "empty.zip"], ["empty.zip"], ["-q", "empty.zip"], ["-d", "eout", "empty.zip"], ["-l", "empty.zip", "a"], ["-t", "empty.zip", "a"]]) await cmpHost(b, f.dir, f.env, args);
  assert.equal((await b.exec("test -e eout")).exitCode, 1);
});

test("unzip B2: -d refuses missing parents like host and rejects symlink parents", async (t) => {
  const f = buildFixture(t);
  writeFileSync(join(f.dir, "afile"), "x");
  mkdirSync(join(f.dir, "exist"));
  const b = makeBash({ files: { "sample.zip": f.zipBytes, "afile": "x" } });
  await b.exec("mkdir exist outside && ln -s outside symp");
  for (const args of [["-d", "deep/nested/dir", "sample.zip"], ["-q", "-d", "deep/nested/dir", "sample.zip"], ["-d", "deep/nested/dir/", "sample.zip"], ["-d", "exist/child", "sample.zip"], ["-d", "exist/a/b", "sample.zip"], ["-d", "afile", "sample.zip"], ["-d", "afile/child", "sample.zip"]]) await cmpHost(b, f.dir, f.env, args);
  assert.equal((await b.exec("test -e deep")).exitCode, 1);
  assert.equal((await b.exec("unzip -d symp/child sample.zip")).exitCode, 2);
});

test("unzip B3: file over existing directory matches host for -n, -o, and default exit 1", async (t) => {
  const f = buildFixture(t);
  const d3 = join(f.dir, "b3");
  mkdirSync(join(d3, "a.txt"), { recursive: true });
  writeFileSync(join(d3, "s.zip"), f.zipBytes);
  const b3 = makeBash({ files: { "s.zip": f.zipBytes } });
  await b3.exec("mkdir a.txt");
  for (const args of [["-n", "s.zip", "a.txt"], ["-qn", "s.zip", "a.txt"], ["-o", "s.zip", "a.txt"], ["-qo", "s.zip", "a.txt"], ["-o", "s.zip", "a.txt", "skip.log"]]) await cmpHost(b3, d3, f.env, args);
  assert.equal((await b3.exec("test -d a.txt && test -f skip.log")).exitCode, 0);
  const rDef = await b3.exec("unzip s.zip a.txt");
  assert.equal(rDef.exitCode, 1);
  assert.match(rDef.stderr, /exists; use -o to overwrite or -n to skip/);
  assert.equal((await b3.exec("test -d a.txt")).exitCode, 0);
});

test("unzip -p API edge keeps 200 KiB random binary bytes exact", async (t) => {
  const { randomBytes } = await import("node:crypto");
  const f = buildFixture(t);
  const rnd = randomBytes(204800), zp = join(f.dir, "rnd.zip");
  writeFileSync(join(f.dir, "rnd.bin"), rnd);
  execFileSync("zip", ["-q", "-9", zp, "rnd.bin"], { cwd: f.dir, env: f.env });
  const r = await makeBash({ files: { "rnd.zip": new Uint8Array(readFileSync(zp)) } }).exec("unzip -p rnd.zip");
  assert.equal(r.exitCode, 0); assert.equal(r.stdoutKind, "bytes");
  assert.deepEqual(latin1ToBytes(r.stdout), new Uint8Array(rnd));
});

test("unzip R3-B1: missing archive matches host stream routing across all modes", async (t) => {
  const f = buildFixture(t);
  const b = makeBash({ files: {} });
  for (const args of [["nosuch.zip"], ["-q", "nosuch.zip"], ["-l", "nosuch.zip"], ["-lq", "nosuch.zip"], ["-t", "nosuch.zip"], ["-tq", "nosuch.zip"], ["-p", "nosuch.zip"], ["-pq", "nosuch.zip"], ["-z", "nosuch.zip"], ["-zq", "nosuch.zip"], ["-d", "out", "nosuch.zip"], ["-o", "nosuch.zip"], ["-n", "nosuch.zip"], ["-j", "nosuch.zip"]]) await cmpHost(b, f.dir, f.env, args);
});

test("unzip R3-B2: archive comment display and -z match host across modes and line endings", async (t) => {
  const f = buildFixture(t);
  const patchCmt = (src, cmt) => { const cb = Buffer.from(cmt); return new Uint8Array(Buffer.concat([src.subarray(0, src.length - 2), Buffer.from([cb.length, 0]), cb])); };
  const cZip = join(f.dir, "c.zip"), ec = new Uint8Array(27), notZip = "not a zip";
  execFileSync("zip", ["-q", "-X", "-0", "-z", cZip, "a.txt"], { cwd: join(f.dir, "src"), env: f.env, input: "my comment\n" });
  const cBytes = new Uint8Array(readFileSync(cZip)), nc = patchCmt(f.zipBytes, ""), crlf = patchCmt(f.zipBytes, "l1\r\nl2\r"), noNl = patchCmt(f.zipBytes, "abc");
  new DataView(ec.buffer).setUint32(0, 0x06054b50, true); new DataView(ec.buffer).setUint16(20, 5, true); ec.set(Buffer.from("hello"), 22);
  for (const [n, d] of [["nc.zip", nc], ["crlf.zip", crlf], ["nonl.zip", noNl], ["ec.zip", ec], ["not.zip", notZip]]) writeFileSync(join(f.dir, n), d);
  const b = makeBash({ files: { "c.zip": cBytes, "nc.zip": nc, "crlf.zip": crlf, "nonl.zip": noNl, "ec.zip": ec, "not.zip": notZip } });
  for (const args of [["-l", "c.zip"], ["-lq", "c.zip"], ["-t", "c.zip"], ["-tq", "c.zip"], ["-p", "c.zip"], ["-pq", "c.zip"], ["-z", "c.zip"], ["-zq", "c.zip"], ["-z", "-l", "c.zip"], ["-z", "-p", "c.zip"], ["-d", "co1", "c.zip"], ["-q", "-d", "co2", "c.zip"], ["-z", "c.zip", "nope"], ["-z", "nc.zip"], ["-zq", "nc.zip"], ["-z", "crlf.zip"], ["-l", "crlf.zip"], ["-z", "nonl.zip"], ["-z", "ec.zip"], ["-zq", "ec.zip"], ["-l", "ec.zip"], ["-t", "ec.zip"], ["-z", "not.zip"], ["-zq", "not.zip"]]) await cmpHost(b, f.dir, f.env, args);
});
