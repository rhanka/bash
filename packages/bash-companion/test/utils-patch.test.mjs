import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";

const read = (b, p) => b.fs.readFile(`/home/user/${p}`);
const exists = (b, p) => b.fs.exists(`/home/user/${p}`);

test("patch applies single-file and multi-file unified diffs with -p strip", async () => {
  const b = makeBash({ files: { "a.txt": "1\n2\n3\n", "b.txt": "b\n" } });
  const diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-b\n+B\n";
  const r = await b.exec("patch -p1", { stdin: diff });
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "patching file a.txt\npatching file b.txt\n", ""]);
  assert.deepEqual([await read(b, "a.txt"), await read(b, "b.txt"), await exists(b, "a.txt.orig")], ["1\ntwo\n3\n", "B\n", false]);
});

test("patch handles default strip, -p0, timestamps, git preamble, and bare empty lines", async () => {
  const b1 = makeBash({ files: { "b.txt": "1\n" } });
  const r1 = await b1.exec("patch", { stdin: "diff --git a/b.txt b/b.txt\n--- a/b.txt\t2026-01-01\n+++ a/b.txt\t2026-01-01\n@@ -1 +1 @@\n-1\n+2\n" });
  assert.deepEqual([r1.exitCode, r1.stdout], [0, "patching file b.txt\n"]);
  assert.equal(await read(b1, "b.txt"), "2\n");
  const b2 = makeBash({ files: { "a/b.txt": "x\n\ny\n" } });
  const r2 = await b2.exec("patch -p0", { stdin: "--- a/b.txt\n+++ a/b.txt\n@@ -1,3 +1,3 @@\n x\n\n-y\n+Y\n" });
  assert.deepEqual([r2.exitCode, r2.stdout], [0, "patching file a/b.txt\n"]);
  assert.equal(await read(b2, "a/b.txt"), "x\n\nY\n");
});

test("patch reports offsets, cumulative offsets, negative offsets, and tie-breaks", async () => {
  const cases = [
    [{ "a.txt": "0\n1\n2\n3\n4\n" }, "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n", "patching file a.txt\nHunk #1 succeeded at 2 (offset 1 line).\n", "0\n1\ntwo\n3\n4\n"],
    [{ "a.txt": "1\n2\n3\n4\n" }, "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -3,3 +3,3 @@\n 1\n-2\n+two\n 3\n", "patching file a.txt\nHunk #1 succeeded at 1 (offset -2 lines).\n", "1\ntwo\n3\n4\n"],
    [{ "a.txt": "1\n2\n3\n1\n2\n3\n" }, "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -2,3 +2,3 @@\n 1\n-2\n+TWO\n 3\n", "patching file a.txt\nHunk #1 succeeded at 1 (offset -1 lines).\n", "1\nTWO\n3\n1\n2\n3\n"],
    [{ "a.txt": "0\n1\n2\n3\n4\nX\n5\n6\n7\n" }, "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+TWO\n 3\n@@ -5,3 +5,3 @@\n 5\n-6\n+SIX\n 7\n", "patching file a.txt\nHunk #1 succeeded at 2 (offset 1 line).\nHunk #2 succeeded at 7 (offset 2 lines).\n", "0\n1\nTWO\n3\n4\nX\n5\nSIX\n7\n"],
  ];
  for (const [files, args, stdin, stdout, expect] of cases) {
    const b = makeBash({ files });
    const r = await b.exec(`patch ${args}`, { stdin });
    assert.deepEqual([r.exitCode, r.stdout, r.stderr, await read(b, "a.txt"), await read(b, "a.txt.orig")], [0, stdout, "", expect, files["a.txt"]]);
  }
});

test("patch handles fuzz matching, -F limits, and prefers exact offsets over fuzz", async () => {
  const b1 = makeBash({ files: { "a.txt": "0\n0\n1\n2\nX\n" } });
  const r1 = await b1.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n" });
  assert.deepEqual([r1.exitCode, r1.stdout], [0, "patching file a.txt\nHunk #1 succeeded at 3 with fuzz 1 (offset 2 lines).\n"]);
  assert.equal(await read(b1, "a.txt"), "0\n0\n1\ntwo\nX\n");
  const b2 = makeBash({ files: { "a.txt": "1\nB\n3\nC\n5\n" } });
  const r2 = await b2.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,5 +1,5 @@\n 1\n 2\n-3\n+THREE\n 4\n 5\n" });
  assert.deepEqual([r2.exitCode, r2.stdout], [0, "patching file a.txt\nHunk #1 succeeded at 1 with fuzz 2.\n"]);
  const b3 = makeBash({ files: { "a.txt": "A\n2\n3\n4\n5\n" } });
  const r3 = await b3.exec("patch -p1 -F0", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,5 +1,5 @@\n 1\n 2\n-3\n+THREE\n 4\n 5\n" });
  assert.deepEqual([r3.exitCode, r3.stdout], [1, "patching file a.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file a.txt.rej\n"]);
  const b4 = makeBash({ files: { "a.txt": "1\n2\nX\n1\n2\n3\n" } });
  const r4 = await b4.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n" });
  assert.equal(r4.stdout, "patching file a.txt\nHunk #1 succeeded at 4 (offset 3 lines).\n");
});

test("patch supports /dev/null create, nested create, delete, -R, and no-newline markers", async () => {
  const b1 = makeBash();
  const r1 = await b1.exec("patch -p1", { stdin: "--- /dev/null\n+++ b/sub/dir/new.txt\n@@ -0,0 +1 @@\n+hi\n\\ No newline at end of file\n" });
  assert.deepEqual([r1.exitCode, r1.stdout], [0, "patching file sub/dir/new.txt\n"]);
  assert.equal(await read(b1, "sub/dir/new.txt"), "hi");
  const b2 = makeBash({ files: { "old.txt": "bye\n" } });
  assert.equal((await b2.exec("patch -p1", { stdin: "--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n" })).exitCode, 0);
  assert.equal(await exists(b2, "old.txt"), false);
  const b3 = makeBash();
  assert.equal((await b3.exec("patch -p1 -R", { stdin: "--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n" })).exitCode, 0);
  assert.equal(await read(b3, "old.txt"), "bye\n");
  const b4 = makeBash({ files: { "ne.txt": "a\nb" } });
  assert.equal((await b4.exec("patch -p1", { stdin: "--- a/ne.txt\n+++ b/ne.txt\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+B\n" })).exitCode, 0);
  assert.equal(await read(b4, "ne.txt"), "a\nB\n");
  const b5 = makeBash({ files: { "old.txt": "a\nb\n" } });
  const r5 = await b5.exec("patch -p1", { stdin: "--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n" });
  assert.deepEqual([r5.exitCode, r5.stdout, await read(b5, "old.txt")], [1, "patching file old.txt\nNot deleting file old.txt as content differs from patch\n", "b\n"]);
});

test("patch writes .rej files, handles -r, partial failures, and reversed/already-applied detection", async () => {
  const b1 = makeBash({ files: { "a.txt": "1\n2\n3\na\nb\nc\n" } });
  const r1 = await b1.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+TWO\n 3\n@@ -4,3 +4,3 @@\n X\n-Y\n+Z\n W\n" });
  assert.deepEqual([r1.exitCode, r1.stdout, await read(b1, "a.txt"), await read(b1, "a.txt.rej")], [1, "patching file a.txt\nHunk #2 FAILED at 4.\n1 out of 2 hunks FAILED -- saving rejects to file a.txt.rej\n", "1\nTWO\n3\na\nb\nc\n", "--- a.txt\n+++ a.txt\n@@ -4,3 +4,3 @@\n X\n-Y\n+Z\n W\n"]);
  const b2 = makeBash({ files: { "a.txt": "1\ntwo\n3\n" } });
  const diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n";
  const r2 = await b2.exec("patch -p1 -N", { stdin: diff });
  assert.equal(r2.exitCode, 1);
  assert.equal(r2.stdout, "patching file a.txt\nReversed (or previously applied) patch detected!  Skipping patch.\n1 out of 1 hunk ignored -- saving rejects to file a.txt.rej\n");
  const r3 = await b2.exec("patch -p1 --batch", { stdin: diff });
  assert.equal(r3.exitCode, 0);
  assert.equal(r3.stdout, "patching file a.txt\nReversed (or previously applied) patch detected!  Assuming -R.\n");
  assert.equal(await read(b2, "a.txt"), "1\n2\n3\n");
  assert.equal(await read(b2, "a.txt.orig"), "1\ntwo\n3\n");
  const b3 = makeBash({ files: { "a.txt": "x\ny\nz\n" } });
  const r4 = await b3.exec("patch -p1 -r -", { stdin: diff });
  assert.equal(r4.exitCode, 1);
  assert.equal(r4.stdout, "patching file a.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED\n");
  assert.equal(await exists(b3, "a.txt.rej"), false);
});

test("patch supports -d, -o, -i, --dry-run, -s, and guards against path traversal", async () => {
  const b1 = makeBash({ files: { "sub/a.txt": "1\n2\n3\n", "escape.txt": "1\n" } });
  const diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n";
  const dry = await b1.exec("patch -p1 -d sub --dry-run", { stdin: diff });
  assert.deepEqual([dry.exitCode, dry.stdout], [0, "checking file a.txt\n"]);
  assert.equal(await read(b1, "sub/a.txt"), "1\n2\n3\n");
  const sil = await b1.exec("patch -p1 -d sub -s -o out.txt", { stdin: diff });
  assert.deepEqual([sil.exitCode, sil.stdout], [0, ""]);
  assert.equal(await read(b1, "sub/out.txt"), "1\ntwo\n3\n");
  const esc = await b1.exec("patch -p1 -d sub -f", { stdin: "--- a/../escape.txt\n+++ b/../escape.txt\n@@ -1 +1 @@\n-1\n+2\n" });
  assert.equal(esc.exitCode, 1);
  assert.match(esc.stdout, /^Ignoring potentially dangerous file name \.\.\/escape\.txt\n/);
  assert.equal(await read(b1, "escape.txt"), "1\n");
  const b2 = makeBash({ files: { "a.txt": "1\n", "p.diff": "--- a/a.txt\n+++ a/a.txt\n@@ -1 +1 @@\n-1\n+2\n" } });
  assert.equal((await b2.exec("patch -p1 -i p.diff")).exitCode, 0);
  assert.equal(await read(b2, "a.txt"), "2\n");
});

test("patch returns exit status 2 on malformed hunks, garbage, and invalid options", async () => {
  const b = makeBash({ files: { "a.txt": "1\n2\n3\n" } });
  assert.equal((await b.exec("patch -p1", { stdin: "" })).exitCode, 0);
  const gar = await b.exec("patch -p1", { stdin: "not a patch\n" });
  assert.deepEqual([gar.exitCode, gar.stderr], [2, "patch: **** Only garbage was found in the patch input.\n"]);
  const mh = await b.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3\n 1\n-2\n+two\n 3\n" });
  assert.deepEqual([mh.exitCode, mh.stdout, mh.stderr], [2, "patching file a.txt\n", "patch: **** malformed patch at line 3: @@ -1,3 +1,3\n\n"]);
  const mc = await b.exec("patch -p1", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,5 +1,3 @@\n 1\n-2\n+two\n 3\n" });
  assert.deepEqual([mc.exitCode, mc.stderr], [2, "patch: **** malformed patch at line 7:  \n\n"]);
  assert.equal((await b.exec("patch --bogus")).exitCode, 2);
  assert.equal((await b.exec("patch -p abc")).exitCode, 2);
  assert.equal((await b.exec("patch -F -1")).exitCode, 2);
  assert.equal((await b.exec("patch -i nope.patch")).exitCode, 2);
  assert.equal((await b.exec("patch -d nodir")).exitCode, 2);
});

test("patch applies pure-insertion hunks at exact GNU positions", async () => {
  const cases = [
    ["1\n2\n3\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+0a\n+0b\n", "patching file a.txt\n", "0a\n0b\n1\n2\n3\n", false],
    ["1\n2\n3\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -3,0 +4,2 @@\n+4\n+5\n", "patching file a.txt\n", "1\n2\n3\n4\n5\n", false],
    ["1\n2\n3\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -1,0 +2,2 @@\n+1a\n+1b\n", "patching file a.txt\n", "1\n1a\n1b\n2\n3\n", false],
    ["", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+a\n+b\n", "patching file a.txt\n", "a\nb\n", false],
    ["1\n2\n3\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1,1 @@\n+0\n@@ -3,0 +5,1 @@\n+4\n", "patching file a.txt\n", "0\n1\n2\n3\n4\n", false],
    ["1\n2\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -5,0 +6,1 @@\n+x\n", "patching file a.txt\nHunk #1 succeeded at 3 (offset -3 lines).\n", "1\n2\nx\n", true],
    ["1\n2", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -2,0 +3,1 @@\n+3\n", "patching file a.txt\n", "1\n2\n3\n", false],
    ["1\n2\n", "-p1", "--- a/a.txt\n+++ b/a.txt\n@@ -2,0 +3,1 @@\n+3\n\\ No newline at end of file\n", "patching file a.txt\n", "1\n2\n3", false],
    ["1\n2\n3\n4\n5\n", "-p1 -R", "--- a/a.txt\n+++ b/a.txt\n@@ -3,0 +4,2 @@\n+4\n+5\n", "patching file a.txt\n", "1\n2\n3\n", false],
    ["0a\n0b\n1\n2\n3\n", "-p1 -R", "--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+0a\n+0b\n", "patching file a.txt\n", "1\n2\n3\n", false],
    ["1\n2\n3\n4\n5\n", "-p1 -N", "--- a/a.txt\n+++ b/a.txt\n@@ -3,0 +4,2 @@\n+4\n+5\n", "patching file a.txt\n", "1\n2\n3\n4\n5\n4\n5\n", false],
  ];
  for (const [initial, args, stdin, stdout, expect, hasOrig] of cases) {
    const b = makeBash({ files: { "a.txt": initial } });
    const r = await b.exec(`patch ${args}`, { stdin });
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, stdout, ""]);
    assert.equal(await read(b, "a.txt"), expect);
    assert.equal(await exists(b, "a.txt.orig"), hasOrig);
  }
});

test("patch enforces containment on operator paths and escaping symlinks", async () => {
  const diff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n";
  const failDiff = "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n X\n-Y\n+Z\n W\n";
  const b = makeBash({ files: { "a.txt": "1\n2\n3\n", "sub/a.txt": "1\n2\n3\n" } });
  await b.fs.writeFile("/home/escape.txt", "keep\n");
  await b.fs.writeFile("/victim.txt", "orig\n");
  await b.fs.writeFile("/secret.patch", diff);
  await b.fs.symlink("/abs/escape.txt", "/home/user/out-link.txt");
  await b.fs.symlink("../esc.rej", "/home/user/rej-link.rej");
  await b.fs.symlink("/secret.patch", "/home/user/in-link.patch");
  await b.fs.symlink("..", "/home/user/dir-link");
  await b.fs.symlink("../realdir", "/home/user/ldir");
  const refused2 = [
    ["patch -p1 -o ../escape.txt", diff],
    ["patch -p1 -o /abs/escape.txt", diff],
    ["patch -p1 -d sub -o ../a.txt", diff],
    ["patch -p1 -r ../esc.rej", failDiff],
    ["patch -p1 -r /abs/esc.rej", failDiff],
    ["patch -p1 -d /", diff],
    ["patch -p1 -d ..", diff],
    ["patch -p1 -i /secret.patch", ""],
    ["patch -p1 -i ../secret.patch", ""],
    ["patch -p1 a.txt /secret.patch", ""],
    ["patch -p1 -o out-link.txt", diff],
    ["patch -p1 -r rej-link.rej", failDiff],
    ["patch -p1 -i in-link.patch", ""],
    ["patch -p1 -d dir-link", diff],
  ];
  for (const [cmd, stdin] of refused2) {
    const r = await b.exec(cmd, { stdin });
    assert.equal(r.exitCode, 2, cmd);
    assert.match(r.stderr, /^patch: \*\*\*\* /);
  }
  for (const [cmd, stdin] of [
    ["patch -p1 /victim.txt", diff],
    ["patch -p1 ../escape.txt", diff],
    ["patch -p1", "--- a/ldir/a.txt\n+++ b/ldir/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n"],
  ]) {
    const r = await b.exec(cmd, { stdin });
    assert.equal(r.exitCode, 1, cmd);
    assert.match(r.stdout, /^Ignoring potentially dangerous file name /);
  }
  assert.equal(await b.fs.readFile("/home/escape.txt"), "keep\n");
  assert.equal(await b.fs.readFile("/victim.txt"), "orig\n");
  assert.equal(await b.fs.exists("/abs/escape.txt"), false);
  assert.equal(await b.fs.exists("/home/esc.rej"), false);
  assert.equal(await b.fs.exists("/a.txt"), false);
  assert.equal(await read(b, "a.txt"), "1\n2\n3\n");
});

test("patch refuses symlinked and non-regular target files like GNU patch", async () => {
  const diff = "--- a/link2.txt\n+++ b/link2.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n";
  const b = makeBash({ files: { "real2.txt": "1\n2\n3\n", "b.txt": "x\n" } });
  await b.fs.symlink("real2.txt", "/home/user/link2.txt");
  await b.fs.symlink("nope.txt", "/home/user/dang.txt");
  await b.fs.mkdir("/home/user/adir");
  for (const args of ["-p1", "-p1 -f", "-p1 -s"]) {
    const r = await b.exec(`patch ${args}`, { stdin: diff });
    assert.deepEqual([r.exitCode, r.stdout, r.stderr], [1, "File link2.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file link2.txt.rej\n", ""]);
  }
  const dry = await b.exec("patch -p1 --dry-run", { stdin: diff });
  assert.deepEqual([dry.exitCode, dry.stdout], [1, "File link2.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored\n"]);
  const outR = await b.exec("patch -p1 -o out.txt", { stdin: diff });
  assert.deepEqual([outR.exitCode, outR.stdout], [1, "File link2.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file out.txt.rej\n"]);
  assert.equal(await read(b, "out.txt"), "");
  const dang = await b.exec("patch -p1", { stdin: "--- a/dang.txt\n+++ b/dang.txt\n@@ -1 +1 @@\n-1\n+2\n" });
  assert.deepEqual([dang.exitCode, dang.stdout], [1, "File dang.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file dang.txt.rej\n"]);
  const orig = await b.exec("patch -p1 link2.txt", { stdin: "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n" });
  assert.deepEqual([orig.exitCode, orig.stdout], [1, "File link2.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file link2.txt.rej\n"]);
  assert.equal(await read(b, "link2.txt.rej"), "--- a.txt\n+++ a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n");
  const dirR = await b.exec("patch -p1", { stdin: "--- a/adir\n+++ b/adir\n@@ -1 +1 @@\n-a\n+b\n" });
  assert.deepEqual([dirR.exitCode, dirR.stdout], [1, "File adir is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file adir.rej\n"]);
  const multi = await b.exec("patch -p1", { stdin: `${diff}--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-x\n+X\n` });
  assert.deepEqual([multi.exitCode, multi.stdout], [1, "File link2.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file link2.txt.rej\npatching file b.txt\n"]);
  assert.equal(await read(b, "real2.txt"), "1\n2\n3\n");
  assert.equal(await exists(b, "link2.txt.orig"), false);
  assert.equal(await read(b, "b.txt"), "X\n");
});

test("patch matches GNU -R unreversed prompt and empty stripped names", async () => {
  const b = makeBash({ files: { "a.txt": "1\n2\n3\n" } });
  const r = await b.exec("patch -p1 -R", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n" });
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [1, "patching file a.txt\nUnreversed patch detected!  Ignore -R? [n] \nApply anyway? [n] \nSkipping patch.\n1 out of 1 hunk ignored -- saving rejects to file a.txt.rej\n", ""]);
  const e = await b.exec("patch -p5", { stdin: "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-1\n+2\n" });
  assert.equal(e.exitCode, 1);
  assert.match(e.stdout, /^can't find file to patch at input line 3\n/);
});

test("patch handles create-when-exists across -f, -t, -N, default, and -R", async () => {
  const diff = "--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hi\n";
  const b1 = makeBash({ files: { "new.txt": "old\n" } });
  const f = await b1.exec("patch -p1 -f", { stdin: diff });
  assert.deepEqual([f.exitCode, f.stdout, f.stderr], [1, "The next patch would create the file new.txt,\nwhich already exists!  Applying it anyway.\npatching file new.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file new.txt.rej\n", ""]);
  assert.deepEqual([await read(b1, "new.txt"), await read(b1, "new.txt.orig"), await read(b1, "new.txt.rej")], ["old\n", "old\n", "--- /dev/null\n+++ new.txt\n@@ -0,0 +1 @@\n+hi\n"]);
  const b2 = makeBash({ files: { "new.txt": "old\n" } });
  const t = await b2.exec("patch -p1 -t", { stdin: diff });
  assert.deepEqual([t.exitCode, t.stdout], [1, "The next patch would create the file new.txt,\nwhich already exists!  Assuming -R.\npatching file new.txt\nHunk #1 FAILED at 1.\nNot deleting file new.txt as content differs from patch\n1 out of 1 hunk FAILED -- saving rejects to file new.txt.rej\n"]);
  assert.deepEqual([await read(b2, "new.txt"), await read(b2, "new.txt.rej")], ["old\n", "--- new.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-hi\n"]);
  const b3 = makeBash({ files: { "new.txt": "hi\n" } });
  assert.equal((await b3.exec("patch -p1 -t", { stdin: diff })).exitCode, 0);
  assert.equal(await exists(b3, "new.txt"), false);
  const b4 = makeBash({ files: { "new.txt": "" } });
  assert.deepEqual([(await b4.exec("patch -p1 -f", { stdin: diff })).exitCode, await read(b4, "new.txt")], [0, "hi\n"]);
  const b5 = makeBash({ files: { "new.txt": "old\n" } });
  const two = await b5.exec("patch -p1 -f", { stdin: `${diff}@@ -2,0 +2,1 @@\n+bye\n` });
  assert.deepEqual([two.exitCode, await read(b5, "new.txt")], [1, "old\nbye\n"]);
  assert.equal((await b5.exec("patch -p1 -N", { stdin: diff })).stdout, "The next patch would create the file new.txt,\nwhich already exists!  Skipping patch.\n1 out of 1 hunk ignored\n");
  const b6 = makeBash({ files: { "new.txt": "old\n" } });
  assert.match((await b6.exec("patch -p1 -R -t", { stdin: "--- a/new.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-hi\n" })).stdout, /when reversed, would create the file new\.txt,\nwhich already exists!  Ignoring -R\./);
});

test("patch handles delete-when-missing across default, -N, -f, -t, and -R", async () => {
  const diff = "--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
  const b1 = makeBash();
  assert.deepEqual([(await b1.exec("patch -p1", { stdin: diff })).exitCode, (await b1.exec("patch -p1", { stdin: diff })).stdout], [1, "The next patch would delete the file old.txt,\nwhich does not exist!  Assume -R? [n] \nApply anyway? [n] \nSkipping patch.\n1 out of 1 hunk ignored\n"]);
  assert.equal((await b1.exec("patch -p1 -N", { stdin: diff })).stdout, "The next patch would delete the file old.txt,\nwhich does not exist!  Skipping patch.\n1 out of 1 hunk ignored\n");
  const f = await b1.exec("patch -p1 -f", { stdin: diff });
  assert.deepEqual([f.exitCode, f.stdout], [1, "The next patch would delete the file old.txt,\nwhich does not exist!  Applying it anyway.\npatching file old.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file old.txt.rej\n"]);
  assert.deepEqual([await exists(b1, "old.txt"), await read(b1, "old.txt.orig"), await read(b1, "old.txt.rej")], [false, "", "--- old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n"]);
  const b2 = makeBash();
  const td = await b2.exec("patch -p1 -t --dry-run", { stdin: diff });
  assert.deepEqual([td.exitCode, td.stdout, await exists(b2, "old.txt")], [0, "The next patch would delete the file old.txt,\nwhich does not exist!  Assuming -R.\nchecking file old.txt\n", false]);
  const t = await b2.exec("patch -p1 -t", { stdin: diff });
  assert.deepEqual([t.exitCode, t.stdout, await read(b2, "old.txt")], [0, "The next patch would delete the file old.txt,\nwhich does not exist!  Assuming -R.\npatching file old.txt\n", "bye\n"]);
  const b3 = makeBash();
  const rt = await b3.exec("patch -p1 -R -t", { stdin: "--- /dev/null\n+++ b/old.txt\n@@ -0,0 +1 @@\n+bye\n" });
  assert.deepEqual([rt.exitCode, await read(b3, "old.txt")], [0, "bye\n"]);
  assert.match(rt.stdout, /when reversed, would delete the file old\.txt,\nwhich does not exist!  Ignoring -R\./);
});

test("patch unlinks default .rej symlinks and refuses .orig and -r symlinks", async () => {
  const diff = "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n X\n-Y\n+Z\n W\n";
  const b1 = makeBash({ files: { "a.txt": "1\n2\n3\n", "real.rej": "R\n" } });
  await b1.fs.symlink("real.rej", "/home/user/a.txt.rej");
  const r1 = await b1.exec("patch -p1", { stdin: diff });
  assert.equal(r1.exitCode, 1);
  assert.equal((await b1.fs.lstat("/home/user/a.txt.rej")).isSymbolicLink, false);
  assert.equal(await read(b1, "real.rej"), "R\n");
  const b2 = makeBash({ files: { "a.txt": "1\n2\n3\n" } });
  await b2.fs.writeFile("/home/esc.rej", "KEEP\n");
  await b2.fs.symlink("../esc.rej", "/home/user/a.txt.rej");
  assert.equal((await b2.exec("patch -p1", { stdin: diff })).exitCode, 1);
  assert.equal((await b2.fs.lstat("/home/user/a.txt.rej")).isSymbolicLink, false);
  assert.equal(await b2.fs.readFile("/home/esc.rej"), "KEEP\n");
  const b3 = makeBash({ files: { "a.txt": "1\n2\n3\n", "real.rej": "R\n" } });
  await b3.fs.symlink("real.rej", "/home/user/custom.rej");
  const r3 = await b3.exec("patch -p1 -r custom.rej", { stdin: diff });
  assert.deepEqual([r3.exitCode, r3.stderr, await read(b3, "real.rej")], [2, "patch: **** Can't create file custom.rej : Too many levels of symbolic links\n", "R\n"]);
  const b4 = makeBash({ files: { "a.txt": "1\n2\n3\n", "real.orig": "O\n" } });
  await b4.fs.symlink("real.orig", "/home/user/a.txt.orig");
  const r4 = await b4.exec("patch -p1", { stdin: diff });
  assert.deepEqual([r4.exitCode, r4.stdout, r4.stderr], [2, "patching file a.txt\nHunk #1 FAILED at 1.\n", "patch: **** Can't create file a.txt.orig : Too many levels of symbolic links\n"]);
  assert.deepEqual([await read(b4, "real.orig"), await exists(b4, "a.txt.rej")], ["O\n", false]);
  const b5 = makeBash({ files: { "a.txt": "1\n2\n3\n" } });
  await b5.fs.mkdir("/home/user/a.txt.orig");
  assert.deepEqual([(await b5.exec("patch -p1", { stdin: diff })).exitCode, (await b5.exec("patch -p1", { stdin: diff })).stderr], [2, "patch: **** Can't create file a.txt.orig : Is a directory\n"]);
});

test("patch checks no-newline markers against target EOF state", async () => {
  const mod = "--- a/a.txt\n+++ a/a.txt\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+B\n\\ No newline at end of file\n", del = "--- a/a.txt\n+++ /dev/null\n@@ -1 +1,0 @@\n-a\n\\ No newline at end of file\n";
  for (const [args, file, diff, code, want, match] of [
    ["-p1", "a\nb\n", mod, 1, "a\nb\n", /Hunk #1 FAILED at 1\./], ["-p1 -f", "a\nb\n", mod, 1, "a\nb\n", /Hunk #1 FAILED at 1\./], ["-p1 -N", "a\nb\n", mod, 1, "a\nb\n", /Hunk #1 FAILED at 1\./],
    ["-p1", "a\n", del, 1, "a\n", /^(?!.*Not deleting).*Reversed/s], ["-p1 -N", "a\n", del, 1, "a\n", /^(?!.*Not deleting).*Skipping patch/s], ["-p1 -f", "a\n", del, 1, "a\n", /^(?!.*Not deleting).*FAILED at 1/s],
    ["-p1", "a\nb", "--- a/a.txt\n+++ a/a.txt\n@@ -1,2 +1,2 @@\n a\n-b\n+B\n", 1, "a\nb", /FAILED at 1/], ["-p1", "a\nb\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,2 +1,2 @@\n a\n b\n\\ No newline at end of file\n", 1, "a\nb\n", /FAILED at 1/],
    ["-p1", "a\nb\nc\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n\\ No newline at end of file\n", 0, "a\nB\nc\n", /with fuzz 1/], ["-p1", "a\nb\nc", "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n", 0, "a\nB\nc", /with fuzz 1/],
  ]) { const b = makeBash({ files: { "a.txt": file } }); const r = await b.exec(`patch ${args}`, { stdin: diff }); assert.equal(r.exitCode, code); assert.equal(await read(b, "a.txt"), want); assert.match(r.stdout, match); }
});
test("patch pads up to 3 missing trailing context lines at EOF", async () => {
  for (const [args, file, diff, code, want, match, rej] of [
    ["-p1", "1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,5 +1,5 @@\n 1\n-2\n+two\n 3\n", 0, "1\ntwo\n3\n", /at 1 with fuzz 2\./], ["-p1", "1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,4 +1,4 @@\n 1\n-2\n+two\n 3\n", 0, "1\ntwo\n3\n", /at 1 with fuzz 1\./], ["-p1", "0\n1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,5 +1,5 @@\n 1\n-2\n+two\n 3\n", 0, "0\n1\ntwo\n3\n", /at 2 with fuzz 2 \(offset 1 line\)\./], ["-p1 -F0", "1\n2\n3\n\n\n\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,6 +1,6 @@\n 1\n-2\n+two\n 3\n", 0, "1\ntwo\n3\n\n\n\n", /^patching file a\.txt\n$/],
    ["-p1", "1\n2\n3\n4\n5\n6\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,6 +1,6 @@\n 1\n-2\n+two\n 3\n", 1, "1\n2\n3\n4\n5\n6\n", /FAILED at 1/, " 3\n \n \n \n"], ["-p1", "1\n2\n3\n4\n5\n6\n7\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,7 +1,7 @@\n 1\n-2\n+two\n 3\n", 2, "1\n2\n3\n4\n5\n6\n7\n", /patching file/], ["-p1", "1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,2 @@\n-2\n", 0, "1\n3\n", /at 2 with fuzz 2 \(offset 1 line\)\./], ["-p1", "1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,2 +1,3 @@\n+x\n", 0, "x\n1\n2\n3\n", /at 1 with fuzz 2\./], ["-p1 -F1", "1\n2\n3\n", "--- a/a.txt\n+++ a/a.txt\n@@ -1,2 +1,3 @@\n+x\n", 1, "1\n2\n3\n", /FAILED at 1/],
  ]) { const b = makeBash({ files: { "a.txt": file } }); const r = await b.exec(`patch ${args}`, { stdin: diff }); assert.equal(r.exitCode, code); assert.equal(await read(b, "a.txt"), want); assert.match(r.stdout, match); if (rej) assert.ok((await read(b, "a.txt.rej")).endsWith(rej)); }
});
test("patch clamps huge hunk-header line numbers to target file length", async () => {
  for (const [args, file, diff, code, want, out] of [
    ["-p1", "x\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999 +99999999999 @@\n-x\n+y\n", 0, "y\n", "patching file a.txt\nHunk #1 succeeded at 1 (offset -99999999998 lines).\n"],
    ["-p1", "x\ny\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999 +99999999999 @@\n-x\n+X\n@@ -2 +2 @@\n-y\n+Y\n", 0, "X\nY\n", "patching file a.txt\nHunk #1 succeeded at 1 (offset -99999999998 lines).\n"],
    ["-p1 -r -", "x\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999 +99999999999 @@\n-z\n+y\n", 1, "x\n", "patching file a.txt\nHunk #1 FAILED at 99999999999.\n1 out of 1 hunk FAILED\n"],
    ["-p1 -R -N", "x\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999 +99999999999 @@\n-x\n+y\n", 1, "x\n", "patching file a.txt\nUnreversed patch detected!  Skipping patch.\n1 out of 1 hunk ignored -- saving rejects to file a.txt.rej\n"],
    ["-p1 -R -f", "x\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999 +99999999999 @@\n-x\n+y\n", 1, "x\n", "patching file a.txt\nHunk #1 FAILED at 99999999999.\n1 out of 1 hunk FAILED -- saving rejects to file a.txt.rej\n"],
    ["-p1", "a\nb\na\nb\n", "--- a/a.txt\n+++ a/a.txt\n@@ -99999999999,2 +99999999999,2 @@\n a\n-b\n+B\n", 0, "a\nb\na\nB\n", "patching file a.txt\nHunk #1 succeeded at 3 (offset -99999999996 lines).\n"],
  ]) { const b = makeBash({ files: { "a.txt": file } }); const t0 = performance.now(); const r = await b.exec(`patch ${args}`, { stdin: diff }); assert.ok(performance.now() - t0 < 1000); assert.deepEqual([r.exitCode, r.stdout, r.stderr, await read(b, "a.txt")], [code, out, "", want]); }
});
test("patch refuses -o and explicit -r when parent directory is missing or not a directory", async () => {
  const ok = "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n 1\n-2\n+two\n 3\n", bad = "--- a/a.txt\n+++ a/a.txt\n@@ -1,3 +1,3 @@\n X\n-Y\n+Z\n W\n";
  for (const [args, files, diff, code, out, err, want, hasOrig] of [
    ["-p1 -o sub/out.txt", { "a.txt": "1\n2\n3\n" }, ok, 2, "", "patch: **** Can't create file sub/out.txt : No such file or directory\n", "1\n2\n3\n", false],
    ["-p1 -o sub/deep/out.txt", { "a.txt": "1\n2\n3\n" }, ok, 2, "", "patch: **** Can't create file sub/deep/out.txt : No such file or directory\n", "1\n2\n3\n", false],
    ["-p1 --dry-run -o sub/out.txt", { "a.txt": "1\n2\n3\n" }, ok, 2, "", "patch: **** Can't create file sub/out.txt : No such file or directory\n", "1\n2\n3\n", false],
    ["-p1 -o sub/out.txt", { "a.txt": "1\n2\n3\n", sub: "hi\n" }, ok, 2, "", "patch: **** Can't create file sub/out.txt : Too many levels of symbolic links\n", "1\n2\n3\n", false],
    ["-p1 -r sub/rej.txt", { "a.txt": "1\n2\n3\n" }, bad, 2, "patching file a.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file sub/rej.txt\n", "patch: **** Can't create file sub/rej.txt : No such file or directory\n", "1\n2\n3\n", true],
    ["-p1 -r sub/rej.txt", { "a.txt": "1\n2\n3\n", sub: "hi\n" }, bad, 2, "patching file a.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file sub/rej.txt\n", "patch: **** Can't create file sub/rej.txt : Too many levels of symbolic links\n", "1\n2\n3\n", true],
    ["-p1 -r sub/rej.txt", { "a.txt": "1\n2\n3\n" }, ok, 0, "patching file a.txt\n", "", "1\ntwo\n3\n", false],
    ["-p1 -o sub/", { "a.txt": "1\n2\n3\n" }, ok, 2, "", "patch: **** Can't create file sub/ : Is a directory\n", "1\n2\n3\n", false],
    ["-p1 -o sub", { "a.txt": "1\n2\n3\n", "sub/.k": "" }, ok, 2, "", "patch: **** Can't create file sub : Is a directory\n", "1\n2\n3\n", false],
    ["-p1 -r sub/", { "a.txt": "1\n2\n3\n" }, bad, 2, "patching file a.txt\nHunk #1 FAILED at 1.\n1 out of 1 hunk FAILED -- saving rejects to file sub/\n", "patch: **** Can't create file sub/ : Is a directory\n", "1\n2\n3\n", true],
  ]) {
    const b = makeBash({ files }); const r = await b.exec(`patch ${args}`, { stdin: diff });
    assert.deepEqual([r.exitCode, r.stdout, r.stderr, await read(b, "a.txt"), await exists(b, "a.txt.orig")], [code, out, err, want, hasOrig], args);
    if (!("sub" in files) && !("sub/.k" in files)) assert.equal(await exists(b, "sub"), false, args);
  }
  const bs = makeBash({ files: { "real.txt": "1\n2\n3\n" } }); await bs.fs.symlink("real.txt", "/home/user/a.txt");
  const rs = await bs.exec("patch -p1 -r sub/rej.txt", { stdin: bad });
  assert.deepEqual([rs.exitCode, rs.stdout, rs.stderr, await exists(bs, "sub")], [2, "File a.txt is not a regular file -- refusing to patch\n1 out of 1 hunk ignored -- saving rejects to file sub/rej.txt\n", "patch: **** Can't create file sub/rej.txt : No such file or directory\n", false]);
  const bd = makeBash(); const rd = await bd.exec("patch -p1 -f", { stdin: "--- a/miss/sub/file.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n" });
  assert.deepEqual([rd.exitCode, await exists(bd, "miss/sub/file.txt.rej")], [1, true]);
});
test("patch rejects line numbers >= 2^63 and NUL bytes in patch headers", async () => {
  for (const [stdin, code, out, err] of [
    ["--- a/a.txt\n+++ a/a.txt\n@@ -9223372036854775808 +9223372036854775808 @@\n-x\n+y\n", 2, "patching file a.txt\n", "patch: **** line number 9223372036854775808 is too large at line 3: @@ -9223372036854775808 +9223372036854775808 @@\n\n"],
    ["--- a/a.txt\n+++ a/a.txt\n@@ -1,9223372036854775808 +1 @@\n-x\n+y\n", 2, "patching file a.txt\n", "patch: **** line number 9223372036854775808 is too large at line 3: @@ -1,9223372036854775808 +1 @@\n\n"],
    ["--- a/a.txt\n+++ a/b\0c.txt\n@@ -1 +1 @@\n-x\n+y\n", 2, "", "patch: **** patch line 2 contains NUL byte\n"],
    ["--- a/b\0c.txt\n+++ a/a.txt\n@@ -1 +1 @@\n-x\n+y\n", 2, "", "patch: **** patch line 1 contains NUL byte\n"],
    ["--- a/a.txt\n+++ a/a.txt\n@@ -1 +1 @@\0x\n-x\n+y\n", 2, "", "patch: **** patch line 3 contains NUL byte\n"],
    ["diff --git a/\0a.txt b/a.txt\n--- a/a.txt\n+++ a/a.txt\n@@ -1 +1 @@\n-x\n+y\n", 2, "", "patch: **** patch line 1 contains NUL byte\n"],
  ]) { const b = makeBash({ files: { "a.txt": "x\n" } }); const r = await b.exec("patch -p1", { stdin }); assert.deepEqual([r.exitCode, r.stdout, r.stderr, await read(b, "a.txt"), await exists(b, "a.txt.orig")], [code, out, err, "x\n", false]); }
});
