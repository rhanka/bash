// Direct tests for the L9b S7 ls completion that oracle cases cannot pin
// (virtual-clock date forms, -t ordering, human sizes, traversal limits).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs } from "@sentropic/bash";

const OLD = new Date(Date.UTC(1965, 2, 4, 12, 0, 0));

test("l9b-s7/13 recent window against the virtual clock (S-L9b-2)", async () => {
  const bash = new Bash({ cwd: "/home/user", files: { "/home/user/f.txt": "x" } });
  let r = await bash.exec("ls -l f.txt");
  assert.equal(r.stdout, "-rw-r--r-- 1 user user     1 Jan  1 00:00 f.txt\n");
  assert.equal(r.exitCode, 0);
  await bash.fs.utimes("/home/user/f.txt", new Date(Date.UTC(1969, 11, 1, 12, 0, 0)), new Date(Date.UTC(1969, 11, 1, 12, 0, 0)));
  r = await bash.exec("ls -l f.txt");
  assert.equal(r.stdout, "-rw-r--r-- 1 user user     1 Dec  1 12:00 f.txt\n");
  await bash.fs.utimes("/home/user/f.txt", new Date(Date.UTC(1969, 0, 1, 12, 0, 0)), new Date(Date.UTC(1969, 0, 1, 12, 0, 0)));
  r = await bash.exec("ls -l f.txt");
  assert.equal(r.stdout, "-rw-r--r-- 1 user user     1 Jan  1  1969 f.txt\n");
});

test("l9b-s7 -t orders by mtime newest first, -tr reverses", async () => {
  const bash = new Bash({ cwd: "/home/user", files: { "/home/user/a.txt": "a", "/home/user/b.txt": "b", "/home/user/c.txt": "c" } });
  await bash.fs.utimes("/home/user/a.txt", new Date(100000), new Date(100000));
  await bash.fs.utimes("/home/user/b.txt", new Date(300000), new Date(300000));
  await bash.fs.utimes("/home/user/c.txt", new Date(200000), new Date(200000));
  assert.equal((await bash.exec("ls -t")).stdout, "b.txt\nc.txt\na.txt\n");
  assert.equal((await bash.exec("ls -tr")).stdout, "a.txt\nc.txt\nb.txt\n");
  assert.equal((await bash.exec("ls -t a.txt b.txt c.txt")).stdout, "b.txt\nc.txt\na.txt\n");
});

test("l9b-s7 -lh human size fields", async () => {
  const sizes = [1023, 1024, 1536, 1999, 123456, 1048575];
  const files = {};
  for (const n of sizes) files[`/home/user/f${n}`] = "x".repeat(n);
  const bash = new Bash({ cwd: "/home/user", files });
  for (const n of sizes) await bash.fs.utimes(`/home/user/f${n}`, OLD, OLD);
  const r = await bash.exec("ls -lh f1023 f1024 f1536 f1999 f123456 f1048575");
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout,
    "-rw-r--r-- 1 user user  1023 Mar  4  1965 f1023\n" +
    "-rw-r--r-- 1 user user  1.0K Mar  4  1965 f1024\n" +
    "-rw-r--r-- 1 user user 1024K Mar  4  1965 f1048575\n" +
    "-rw-r--r-- 1 user user  121K Mar  4  1965 f123456\n" +
    "-rw-r--r-- 1 user user  1.5K Mar  4  1965 f1536\n" +
    "-rw-r--r-- 1 user user  2.0K Mar  4  1965 f1999\n");
});

test("l9b-s7 traversal entry limit ends the exec with 126", async () => {
  const bash = new Bash({
    cwd: "/home/user",
    executionLimits: { maxTraversalEntries: 2 },
    files: { "/home/user/a": "1", "/home/user/b": "2", "/home/user/c": "3" },
  });
  const r = await bash.exec("ls");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: maxTraversalEntries exceeded\n");
});

test("l9b-s7 traversal work limit ends the exec with 126", async () => {
  const bash = new Bash({
    cwd: "/home/user",
    executionLimits: { maxTraversalWork: 1 },
    files: { "/home/user/a": "1", "/home/user/b": "2", "/home/user/sub/c": "3" },
  });
  const r = await bash.exec("ls -R");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: maxTraversalWork exceeded\n");
});

test("l9b-s7 traversal depth limit ends the exec with 126", async () => {
  const files = { "/home/user/sub/deep/leaf.txt": "leaf\n" };
  const limited = new Bash({ cwd: "/home/user", executionLimits: { maxTraversalDepth: 0 }, files });
  const r = await limited.exec("ls -R");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stdout, "");
  assert.equal(r.stderr, "bash: maxTraversalDepth exceeded\n");
  const plain = new Bash({ cwd: "/home/user", executionLimits: { maxTraversalDepth: 0 }, files });
  assert.equal((await plain.exec("ls")).exitCode, 0);
});

test("l9b-s7 statuses: scan error 1, missing operand 2", async () => {
  const bash = new Bash({ cwd: "/home/user", files: { "/home/user/a.txt": "x" } });
  assert.equal((await bash.exec("ls -x a.txt")).exitCode, 1);
  assert.equal((await bash.exec("ls nope")).exitCode, 2);
  assert.equal((await bash.exec("ls -d nope")).exitCode, 2);
  const r = await bash.exec("ls -d nope");
  assert.equal(r.stderr, "ls: cannot access 'nope': No such file or directory\n");
});

test("l9b-s7 mounted realpath ENOSPC terminates the command", async () => {
  const ram = new InMemoryFs({ "/d/file": "" });
  let reads = 0;
  const fs = {
    stat: ram.stat.bind(ram),
    lstat: ram.lstat.bind(ram),
    async realpath(path) {
      assert.equal(path, "/d");
      throw new Error("ENOSPC: injected realpath failure");
    },
    async readdirWithFileTypes(path) {
      reads++;
      return ram.readdirWithFileTypes(path);
    },
  };
  const r = await new Bash({ cwd: "/", fs }).exec("ls -R d");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stdout, "");
  assert.match(r.stderr, /memory/i);
  assert.equal(reads, 0);
});

test("l9b-s7 mounted listing errors follow operand order after stdout", async () => {
  const ram = new InMemoryFs({ "/a/inside": "", "/z/inside": "", "/ok": "" });
  const reads = [];
  const fs = {
    stat: ram.stat.bind(ram),
    lstat: ram.lstat.bind(ram),
    realpath: ram.realpath.bind(ram),
    async readdirWithFileTypes(path) {
      reads.push(path);
      throw new Error("EACCES: injected listing failure");
    },
  };
  const r = await new Bash({ cwd: "/", fs }).exec("ls z missing a ok");
  assert.deepEqual(reads, ["/a", "/z"]);
  assert.equal(r.exitCode, 2);
  assert.equal(r.stdout, "ok\n");
  assert.equal(r.stderr,
    "ls: z: Permission denied\nls: missing: No such file or directory\nls: a: Permission denied\n");
});

test("l9b-s7 size sorting stays within bounded work and charges traversal", async () => {
  const names = Array.from({ length: 2048 }, (_, i) => `f${String(i).padStart(4, "0")}`);
  const files = Object.fromEntries(names.map((name, i) => [`/d/${name}`, "x".repeat(i)]));
  const options = { cwd: "/d", files };
  const bounded = new Bash({
    ...options, executionLimits: { maxWorkUnits: 180_000, maxTraversalWork: 120_000 },
  });
  const sorted = await bounded.exec("ls -S");
  assert.equal(sorted.exitCode, 0, sorted.stderr);
  assert.equal(sorted.stdout, names.toReversed().join("\n") + "\n");

  // The scan alone fits. Sorting must charge the same traversal budget.
  const limited = new Bash({ ...options, executionLimits: { maxTraversalWork: 16_384 } });
  const overflow = await limited.exec("ls -S");
  assert.equal(overflow.exitCode, 126);
  assert.equal(overflow.stdout, "");
  assert.equal(overflow.stderr, "bash: maxTraversalWork exceeded\n");
});
