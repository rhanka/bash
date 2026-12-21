import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";

const H_EMPTY = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";
const H_ABC = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";
const H_112 = "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909";
const S_112 = "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
const H_BIN = "af3563a02e963d9324dc62c9be6c9f9e4a129ee9043c1927e6f03d3c94879a126890878a944a428a1d76138c3e109d090f292b24e4b52452908663be26552647";

test("sha512sum matches FIPS 180-4 NIST vectors on stdin and files", async () => {
  const b = makeBash({ files: { empty: "", abc: "abc", multi: S_112, raw: new Uint8Array([0, 1, 127, 128, 255]) } });
  assert.equal((await b.exec("printf '' | sha512sum")).stdout, `${H_EMPTY}  -\n`);
  assert.equal((await b.exec("printf abc | sha512sum")).stdout, `${H_ABC}  -\n`);
  assert.equal((await b.exec("sha512sum empty abc multi")).stdout, `${H_EMPTY}  empty\n${H_ABC}  abc\n${H_112}  multi\n`);
  assert.equal((await b.exec("sha512sum -b abc")).stdout, `${H_ABC} *abc\n`);
  assert.equal((await b.exec("sha512sum -t abc")).stdout, `${H_ABC}  abc\n`);
  assert.equal((await b.exec("sha512sum --tag abc")).stdout, `SHA512 (abc) = ${H_ABC}\n`);
  assert.equal((await b.exec("sha512sum -z abc")).stdout, `${H_ABC}  abc\0`);
  assert.equal((await b.exec("sha512sum raw")).stdout, `${H_BIN}  raw\n`);
});

test("sha512sum escapes special filenames unless -z is set", async () => {
  const b = makeBash({ files: { "a\\b": "abc", "a\nb": "abc" } });
  assert.equal((await b.exec("sha512sum 'a\\b'")).stdout, `\\${H_ABC}  a\\\\b\n`);
  assert.equal((await b.exec("sha512sum $'a\\nb'")).stdout, `\\${H_ABC}  a\\nb\n`);
  assert.equal((await b.exec("sha512sum -z 'a\\b'")).stdout, `${H_ABC}  a\\b\0`);
  assert.equal((await b.exec("sha512sum --tag 'a\\b'")).stdout, `\\SHA512 (a\\\\b) = ${H_ABC}\n`);
});

test("sha512sum -c verifies standard, binary, BSD tag, and escaped lists", async () => {
  const list = `# comment\n\n${H_ABC}  abc\n${H_EMPTY} *empty\nSHA512 (multi) = ${H_112}\n\\${H_ABC}  a\\\\b\n`;
  const b = makeBash({ files: { abc: "abc", empty: "", multi: S_112, "a\\b": "abc", "sums.txt": list } });
  const r = await b.exec("sha512sum -c sums.txt");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stderr, "");
  assert.equal(r.stdout, "abc: OK\nempty: OK\nmulti: OK\na\\b: OK\n");
  const q = await b.exec("sha512sum -c --quiet sums.txt");
  assert.equal(q.exitCode, 0);
  assert.equal(q.stdout, "");
  const s = await b.exec("sha512sum -c --status sums.txt");
  assert.equal(s.exitCode, 0);
  assert.equal(s.stdout, "");
});

test("sha512sum -c handles mismatch, malformed, missing, --strict, -w, --ignore-missing", async () => {
  const b = makeBash({
    files: {
      abc: "xyz",
      ok: "abc",
      bad: `not a checksum\n${H_ABC}  ok\n`,
      miss: `${H_ABC}  nope\n${H_ABC}  ok\n`,
      onlymiss: `${H_ABC}  nope\n`,
      fail: `${H_ABC}  abc\n`,
    },
  });
  const m = await b.exec("sha512sum -c fail");
  assert.equal(m.exitCode, 1);
  assert.equal(m.stdout, "abc: FAILED\n");
  assert.match(m.stderr, /WARNING: 1 computed checksum did NOT match/);
  const st = await b.exec("sha512sum -c --status fail");
  assert.equal(st.exitCode, 1);
  assert.equal(st.stdout, "");
  assert.equal(st.stderr, "");
  const w = await b.exec("sha512sum -c -w bad");
  assert.equal(w.exitCode, 0);
  assert.match(w.stderr, /bad: 1: improperly formatted SHA512 checksum line/);
  assert.match(w.stderr, /WARNING: 1 line is improperly formatted/);
  const str = await b.exec("sha512sum -c --strict bad");
  assert.equal(str.exitCode, 1);
  const im = await b.exec("sha512sum -c --ignore-missing miss");
  assert.equal(im.exitCode, 0);
  assert.equal(im.stdout, "ok: OK\n");
  const im0 = await b.exec("sha512sum -c --ignore-missing onlymiss");
  assert.equal(im0.exitCode, 1);
  assert.match(im0.stderr, /no file was verified/);
  const none = await b.exec("printf 'bad line\\n' | sha512sum -c");
  assert.equal(none.exitCode, 1);
  assert.match(none.stderr, /'standard input': no properly formatted checksum lines found/);
});

test("sha512sum reports errors for invalid options, conflicts, and bad paths", async () => {
  const b = makeBash({ files: { dir: { "x": "1" }, f: "abc" } });
  await b.exec("mkdir -p sub");
  assert.equal((await b.exec("sha512sum nope")).exitCode, 1);
  assert.match((await b.exec("sha512sum nope")).stderr, /No such file or directory/);
  assert.match((await b.exec("sha512sum sub")).stderr, /Is a directory/);
  assert.equal((await b.exec("sha512sum --unknown")).exitCode, 1);
  assert.equal((await b.exec("sha512sum -Z")).exitCode, 1);
  assert.equal((await b.exec("sha512sum --tag -t f")).exitCode, 1);
  assert.equal((await b.exec("sha512sum --tag -c f")).exitCode, 1);
  assert.equal((await b.exec("sha512sum -c -b f")).exitCode, 1);
  for (const flag of ["--quiet", "--status", "--strict", "-w", "--ignore-missing"]) {
    const r = await b.exec(`sha512sum ${flag} f`);
    assert.equal(r.exitCode, 1, flag);
    assert.match(r.stderr, /meaningful only when verifying/);
  }
});
