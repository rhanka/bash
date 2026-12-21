import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { deflateRawSync } from "node:zlib";
import { makeBash, latin1ToBytes } from "./helpers.mjs";
import { inflateRaw } from "../src/utils/inflate.js";

const TMP_BASE = new URL("../../../tmp", import.meta.url).pathname;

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
  assert.equal(r.exitCode, 0);
  assert.equal(r.stderr, "");
  assert.equal(r.stdoutKind, "bytes");
  const expected = new Uint8Array(f.hostBuf("-p", f.zipPath, "sub/bin.dat"));
  assert.deepEqual(latin1ToBytes(r.stdout), expected);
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
  assert.equal(rDef.exitCode, 1);
  assert.match(rDef.stderr, /exists; use -o to overwrite or -n to skip/);
  assert.equal((await b.exec("cat a.txt")).stdout, "old\n");
  const rNever = await b.exec("unzip -qn sample.zip a.txt");
  assert.equal(rNever.exitCode, 0);
  assert.equal(rNever.stderr, "");
  assert.equal((await b.exec("cat a.txt")).stdout, "old\n");
  const rOver = await b.exec("unzip -qo sample.zip a.txt");
  assert.equal(rOver.exitCode, 0);
  assert.equal((await b.exec("cat a.txt")).stdout, "hello\n");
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
  const cases = [
    new Uint8Array(0),
    enc.encode("hi"),
    enc.encode("The quick brown fox jumps over the lazy dog. ".repeat(30)),
    Uint8Array.from({ length: 1024 }, (_, i) => (i * 37) & 0xff),
  ];
  for (const data of cases) {
    const comp = new Uint8Array(deflateRawSync(data));
    assert.deepEqual(inflateRaw(comp, Math.max(data.length, 16)), data);
  }
  const big = new Uint8Array(5000).fill(0x41);
  const compBig = new Uint8Array(deflateRawSync(big));
  assert.throws(() => inflateRaw(compBig, 100), (e) => e.exitCode === 50);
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
  const b = makeBash({
    files: {
      "sample.zip": f.zipBytes,
      "withdir.zip": new Uint8Array(readFileSync(dirZip)),
      "not.zip": "not a zip",
    },
  });
  await b.exec("mkdir adir.zip");
  const { spawnSync } = await import("node:child_process");
  const q = (s) => (/^[A-Za-z0-9_./-]+$/.test(s) ? s : `'${s}'`);
  const check = async (args) => {
    const r = await b.exec(["unzip", ...args].map(q).join(" "));
    const h = spawnSync("unzip", args, { cwd: f.dir, env: f.env, encoding: "utf8" });
    assert.equal(r.exitCode, h.status, args.join(" "));
    assert.equal(r.stdout, h.stdout, `stdout: ${args.join(" ")}`);
    assert.equal(r.stderr, h.stderr, `stderr: ${args.join(" ")}`);
  };
  await check(["-d", "o1", "sample.zip"]);
  await check(["-d", "o2", "withdir.zip"]);
  await check(["-n", "-d", "o1", "sample.zip", "a.txt"]);
  await check(["-o", "-d", "o1", "sample.zip", "a.txt"]);
  await check(["-t", "sample.zip"]);
  await check(["-t", "sample.zip", "a.txt"]);
  await check(["-t", "withdir.zip", "sub/", "a.txt"]);
  await check(["-t", "sample.zip", "-x", "a.txt"]);
  await check(["-tq", "sample.zip"]);
  await check(["-tq", "sample.zip", "a.txt"]);
  await check(["-t", "sample.zip", "*.none"]);
  await check(["-tq", "sample.zip", "*.none"]);
  await check(["-t", "sample.zip", "-x", "*"]);
  await check(["-d", "o1", "sample.zip", "*.none"]);
  await check(["-qd", "o1", "sample.zip", "*.none"]);
  await check(["-d", "o3", "sample.zip", "a.txt", "*.none"]);
  await check(["-d", "o3", "sample.zip", "-x", "*"]);
  await check(["-p", "sample.zip", "*.none"]);
  await check(["-l", "sample.zip", "*.none"]);
  await check(["-lq", "sample.zip", "*.none"]);
  await check(["nope.zip"]);
  await check(["adir.zip"]);
  await check(["-x", "nope"]);
  await check(["-d"]);
  await check(["-d", "o4", "not.zip"]);
  await check(["-q", "not.zip"]);
  await check(["-t", "not.zip"]);
  await check(["-p", "not.zip"]);
  await check(["-l", "sample.zip", "[]a]"]);
});

test("unzip -p API edge keeps 200 KiB random binary bytes exact", async (t) => {
  const { randomBytes } = await import("node:crypto");
  const f = buildFixture(t);
  const rnd = randomBytes(204800);
  writeFileSync(join(f.dir, "rnd.bin"), rnd);
  const zp = join(f.dir, "rnd.zip");
  execFileSync("zip", ["-q", "-9", zp, "rnd.bin"], { cwd: f.dir, env: f.env });
  const b = makeBash({ files: { "rnd.zip": new Uint8Array(readFileSync(zp)) } });
  const r = await b.exec("unzip -p rnd.zip");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdoutKind, "bytes");
  assert.deepEqual(latin1ToBytes(r.stdout), new Uint8Array(rnd));
});
