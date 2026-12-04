// L7a gate 3, part 1: `__vfs` runs every VfsAccess operation from a kernel fiber on the shell's own volume
// and on a separately stored InMemoryFs served as a host mount (each encoded batch within 1 MiB).
import { test } from "node:test";
import assert from "node:assert/strict";
import { InMemoryFs, bash, internal } from "./kt.mjs";

const SCRIPT = [
  ["__vfs write /a/b/c hello", 0, ""],
  ["__vfs read /a/b/c", 0, "hello"],
  ["__vfs ln -s /a/b/c /l", 0, ""],
  ["__vfs readlink /l", 0, "/a/b/c\n"],
  ["__vfs realpath /l", 0, "/a/b/c\n"],
  ["__vfs append /l +", 0, ""],
  ["__vfs read /a/b/c", 0, "hello+"],
  ["__vfs readdir /a/b", 0, "file c\n"],
  ["__vfs exists /a/b/c", 0, "1\n"],
  ["__vfs exists /nope", 0, "0\n"],
  ["__vfs cp -r /a /z", 0, ""],
  ["__vfs mv /z /y", 0, ""],
  ["__vfs read /y/b/c", 0, "hello+"],
  ["__vfs mkdir -p 700 /m/n", 0, ""],
  ["__vfs excl file 640 /m/e", 0, ""],
  ["__vfs excl file 640 /m/e", 1, "err:exists\n"],
  ["__vfs chmod 600 /m/e", 0, ""],
  ["__vfs utimes 5 /m/e", 0, ""],
  ["__vfs rm /m", 1, "err:not-empty\n"],
  ["__vfs rm -r /m", 0, ""],
  ["__vfs stat /m", 1, "err:not-found\n"],
];

async function replay(b) {
  for (const [script, code, out] of SCRIPT) {
    const r = await b.exec(script);
    assert.deepEqual([r.exitCode, code ? r.stderr : r.stdout], [code, out], script);
  }
}

test("__vfs runs every operation on the shell's own volume", async () => {
  const b = bash({});
  await replay(b);
  const r = await b.exec("__vfs lstat /l");
  assert.match(r.stdout, /^symlink 777 6 \d+\n$/);
  await b.exec("__vfs ln /y/b/c /hard");
  const [x, y] = [await b.exec("__vfs stat /hard"), await b.exec("__vfs stat /y/b/c")];
  assert.equal(x.stdout, y.stdout, "a hard link shares the identity");
});

test("__vfs runs the same operations on a host-mounted InMemoryFs", async () => {
  const fs = new InMemoryFs(undefined, { hooks: internal() });
  await replay(bash({ fs }));
  assert.equal(await fs.readFile("/y/b/c"), "hello+");
});

test("__vfs reads and writes 2.5 MiB through a host mount in 1 MiB batches", async () => {
  const batches = [];
  const fs = new InMemoryFs(undefined, { hooks: internal() });
  const limits = { maxStringLength: 8 << 20, maxOutputSize: 8 << 20 };
  const b = bash({ fs, executionLimits: limits }, { onHostCall: (req) => req.tag === "fs-batch" && batches.push(req.val.ops[0]) });
  const data = "x".repeat(2_621_440);
  // 2^19 bytes doubled in the shell, then five copies: 2,621,440 bytes without a large script.
  const build = `a=x; ${"a=$a$a; ".repeat(19)}b=$a$a$a$a$a; __vfs write /big "$b"`;
  assert.equal((await b.exec(build)).exitCode, 0);
  assert.deepEqual(batches.map((op) => [op.tag, op.val.data.length]), [["write-file", 1_048_500], ["write-file", 1_048_500], ["write-file", 524_440]]);
  assert.equal((await fs.readFileBuffer("/big")).length, 2_621_440);
  batches.length = 0;
  const r = await b.exec("__vfs read /big");
  assert.equal(r.stdout, data);
  assert.deepEqual(batches.map((op) => op.tag), ["read-file", "read-file", "read-file"]);
});
