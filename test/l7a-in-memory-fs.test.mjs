// L7a host side of InMemoryFs (spec/lots/L7a.md §5.2-§5.4): encodings, `maxTotalBytes`, identities,
// lazy providers, and a shell redirect that meets the byte cap.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash, InMemoryFs } from "../host/index.js";

test("the seven encodings round-trip; other spellings read and write UTF-8", async () => {
  const fs = new InMemoryFs();
  const cases = [["utf8", "café", "Y2Fmw6k="], ["utf-8", "café", "Y2Fmw6k="], ["ascii", "abc", "YWJj"],
    ["latin1", "café", "Y2Fm6Q=="], ["binary", "café", "Y2Fm6Q=="], ["base64", "SGVsbG8=", "SGVsbG8="],
    ["hex", "48656c6c6f", "SGVsbG8="], ["BASE64", "SGVsbG8=", "U0dWc2JHOD0="]];
  for (const [encoding, text, b64] of cases) {
    await fs.writeFile("/f", text, encoding);
    assert.equal(btoa(String.fromCharCode(...await fs.readFileBuffer("/f"))), b64, encoding);
    assert.equal(await fs.readFile("/f", { encoding }), text, encoding);
  }
  fs.writeFileSync("/s", " SGVs\nbG8 ", "base64");
  assert.equal(await fs.readFile("/s"), "Hello");
});

test("base64 reads stay pure JS without Buffer, on a buffer above 128 KiB", async () => {
  const saved = globalThis.Buffer;
  try {
    globalThis.Buffer = undefined;
    const fs = new InMemoryFs();
    const bytes = Uint8Array.from({ length: 131_075 }, (_, i) => i * 7);
    await fs.writeFile("/big", bytes);
    const text = await fs.readFile("/big", "base64");
    await fs.writeFile("/back", text, "base64");
    assert.deepEqual(await fs.readFileBuffer("/back"), bytes);
  } finally {
    globalThis.Buffer = saved;
  }
});

test("maxTotalBytes: validation, exact cap, credit on overwrite and hard-link sharing", async () => {
  for (const bad of [-1, NaN, 1.5, 2 ** 53, "8"]) {
    assert.throws(() => new InMemoryFs(undefined, { maxTotalBytes: bad }), /InMemoryFs: invalid maxTotalBytes/);
  }
  assert.throws(() => new InMemoryFs(undefined, null), TypeError);
  new InMemoryFs(undefined, { maxTotalBytes: null });
  new InMemoryFs(undefined, []);
  const fs = new InMemoryFs(undefined, { maxTotalBytes: 10 });
  await fs.writeFile("/a", "0123456789");
  await assert.rejects(fs.writeFile("/b", "x"), { code: "ENOSPC" });
  await fs.writeFile("/a", "abcdefghij");
  await fs.mv("/a", "/sub/moved");
  await fs.link("/sub/moved", "/twin");
  assert.equal(await fs.readFile("/twin"), "abcdefghij");
});

test("identities: memfs:<n> per volume, shared by hard links, split by a write; links and dirs", async () => {
  const one = new InMemoryFs({ "/f": "x" });
  const two = new InMemoryFs({ "/g": "y" });
  assert.equal((await one.stat("/f")).identity, "memfs:1");
  assert.equal((await two.stat("/g")).identity, "memfs:1");
  await one.link("/f", "/h");
  assert.equal((await one.stat("/h")).identity, "memfs:1");
  await one.writeFile("/h", "z");
  assert.notEqual((await one.stat("/h")).identity, "memfs:1");
  await one.symlink("/f", "/s");
  assert.equal((await one.lstat("/s")).identity, undefined);
  assert.equal((await one.stat("/s")).identity, "memfs:1");
  assert.equal("ino" in (await one.stat("/f")), false);
  await one.mkdir("/d");
  await assert.rejects(one.link("/d", "/d2"), { code: "EPERM", message: "EPERM: operation not permitted, link '/d'" });
});

test("lazy providers: deferred, called once per materialization, replaced without a call", async () => {
  const calls = [];
  const fs = new InMemoryFs({ "/a": () => (calls.push("a"), "A"), "/b": async () => (calls.push("b"), Uint8Array.of(66)) });
  fs.writeFileLazy("/dir/c", () => (calls.push("c"), "C"), { mode: 0o600 });
  assert.deepEqual(await fs.readdir("/"), ["a", "b", "dir"]);
  assert.deepEqual(calls, []);
  assert.equal(await fs.readFile("/a"), "A");
  assert.equal(await fs.readFile("/a"), "A");
  assert.equal(await fs.readFile("/b"), "B");
  assert.equal((await fs.stat("/dir/c")).mode, 0o600);
  await fs.writeFile("/a", "new");
  assert.deepEqual(calls, ["a", "b", "c"]);
  fs.writeFileLazy("/bad", 42);
  await assert.rejects(fs.readFile("/bad"), TypeError);
});

test("a shell redirect that meets maxTotalBytes fails with ENOSPC and keeps the volume", async () => {
  for (const isolation of ["separate", "shared"]) {
    const fs = new InMemoryFs(undefined, { maxTotalBytes: 32_768 });
    const bash = new Bash({ fs, isolation, cwd: "/" });
    const r = await bash.exec("echo 1234 > /a; printf '%40000s' x > /f; echo rc=$?; cat /a");
    assert.equal(r.stdout, "rc=1\n1234\n", isolation);
    assert.equal(r.stderr, "bash: /f: cannot write file\n", isolation);
    assert.ok((await fs.stat("/f")).size < 40_000, isolation);
    await assert.rejects(fs.writeFile("/g", "x".repeat(32_768)), { code: "ENOSPC" });
    assert.equal(await fs.readFile("/a"), "1234\n");
  }
});
