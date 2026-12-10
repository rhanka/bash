// L9b S7 parity replay (ls) + direct Group D assertions (cases 12 and 15).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9BS7_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s7/10-long-files": "pending-l9b-s5",
    "l9b-s7/11-long-human": "pending-l9b-s5",
    "l9b-s7/17-long-two-dirs": "pending-l9b-s5",
    "l9b-s7/12-long-links": "P-L9b-15 pending-l9b-s5 pending-l9b-s6",
    "l9b-s7/15-recursive-link": "P-L9b-14 pending-l9b-s6",
    "l9b-s7/19-operand-classify": "pending-l9b-s6",
    ...baseExclusions.cases,
  },
};

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9b-s7"),
  snapshotsDir: path("../cases/l9b-s7"),
  exclusions: L9BS7_EXCLUSIONS,
  reportPath: path("../../tmp/parity-report-l9b-s7.json"),
});

const OLD = new Date(Date.UTC(1965, 2, 4, 12, 0, 0));

async function linkShell() {
  const bash = new Bash({
    cwd: "/home/user",
    files: {
      "/home/user/banana.txt": "0123456789",
      "/home/user/sub/inner.txt": "inner\n",
      "/home/user/sub/deep/leaf.txt": "leaf\n",
      "/home/user/zero.txt": { content: "z\n", mode: 0 },
    },
  });
  await bash.fs.symlink("banana.txt", "/home/user/link.txt");
  await bash.fs.symlink("missing-target", "/home/user/dangling.txt");
  await bash.fs.symlink("sub", "/home/user/dirlink");
  for (const p of ["banana.txt", "sub", "sub/inner.txt", "sub/deep", "sub/deep/leaf.txt"]) {
    await bash.fs.utimes(`/home/user/${p}`, OLD, OLD);
  }
  return bash;
}

test("l9b-s7/12-long-links direct (P-L9b-15)", async () => {
  const bash = await linkShell();
  const run = async (script) => {
    const r = await bash.exec(script);
    return [r.stdout, r.stderr, r.exitCode];
  };
  assert.deepEqual(await run("ls -l"), [
    "total 6\n" +
    "-rw-r--r-- 1 user user    10 Mar  4  1965 banana.txt\n" +
    "-rw-r--r-- 1 user user     0 Jan  1 00:00 dangling.txt\n" +
    "drwxr-xr-x 1 user user     0 Mar  4  1965 dirlink\n" +
    "-rw-r--r-- 1 user user    10 Mar  4  1965 link.txt\n" +
    "drwxr-xr-x 1 user user     0 Mar  4  1965 sub\n" +
    "---------- 1 user user     2 Jan  1 00:00 zero.txt\n",
    "", 0,
  ]);
  assert.deepEqual(await run("ls -l dirlink"), [
    "total 2\n" +
    "drwxr-xr-x 1 user user     0 Mar  4  1965 deep\n" +
    "-rw-r--r-- 1 user user     6 Mar  4  1965 inner.txt\n",
    "", 0,
  ]);
  assert.deepEqual(await run("ls -ld dirlink"), [
    "drwxr-xr-x 1 user user     0 Mar  4  1965 dirlink\n", "", 0,
  ]);
  assert.deepEqual(await run("ls -l zero.txt"), [
    "---------- 1 user user     2 Jan  1 00:00 zero.txt\n", "", 0,
  ]);
  assert.deepEqual(await run("ls -F"), [
    "banana.txt\ndangling.txt@\ndirlink@\nlink.txt@\nsub/\nzero.txt\n", "", 0,
  ]);
});

async function triple(bash, script) {
  const r = await bash.exec(script);
  return [r.stdout, r.stderr, r.exitCode];
}

async function touchOld(bash, paths) {
  for (const p of paths) await bash.fs.utimes(`/home/user/${p}`, OLD, OLD);
}

test("l9b-s7/10-long-files direct (pending touch, S5)", async () => {
  const bash = new Bash({
    cwd: "/home/user",
    files: {
      "/home/user/banana.txt": "0123456789",
      "/home/user/Apple.txt": "abc",
      "/home/user/cherry.txt": "0123456789",
      "/home/user/sub/inner.txt": "inner\n",
      "/home/user/sub/deep/leaf.txt": "leaf\n",
      "/home/user/exec.sh": { content: "#!/bin/sh\n", mode: 493 },
      "/home/user/small": "x",
      "/home/user/big.txt": " ".repeat(123456),
    },
  });
  await touchOld(bash, ["banana.txt", "Apple.txt", "cherry.txt", "small", "exec.sh", "big.txt", "sub", "sub/deep", "sub/inner.txt", "sub/deep/leaf.txt"]);
  const line = (size, name) => `-rw-r--r-- 1 user user ${String(size).padStart(5)} Mar  4  1965 ${name}\n`;
  assert.deepEqual(await triple(bash, "ls -l banana.txt"), [line(10, "banana.txt"), "", 0]);
  assert.deepEqual(await triple(bash, "ls -l banana.txt Apple.txt cherry.txt small big.txt sub"), [
    line(3, "Apple.txt") + line(10, "banana.txt") + line(123456, "big.txt") + line(10, "cherry.txt") + line(1, "small") +
    "\nsub:\ntotal 2\ndrwxr-xr-x 1 user user     0 Mar  4  1965 deep\n" + line(6, "inner.txt"), "", 0,
  ]);
  assert.deepEqual(await triple(bash, "ls -l big.txt"), [line(123456, "big.txt"), "", 0]);
  assert.deepEqual(await triple(bash, "ls -l sub/deep"), [
    "total 1\n" + line(5, "leaf.txt"), "", 0,
  ]);
});

test("l9b-s7/11-long-human direct (pending touch, S5)", async () => {
  const sizes = [1023, 1024, 1536, 1999, 1048575, 1048576, 123456, 3000];
  const files = {};
  for (const n of sizes) files[`/home/user/f${n}`] = "x".repeat(n);
  const bash = new Bash({ cwd: "/home/user", files });
  await touchOld(bash, sizes.map((n) => `f${n}`));
  const line = (size, name) => `-rw-r--r-- 1 user user ${size} Mar  4  1965 ${name}\n`;
  assert.deepEqual(await triple(bash, "ls -lh f1023 f1024 f1536 f1999"), [
    line(" 1023", "f1023") + line(" 1.0K", "f1024") + line(" 1.5K", "f1536") + line(" 2.0K", "f1999"), "", 0,
  ]);
  assert.deepEqual(await triple(bash, "ls -lh f1048575 f1048576 f123456 f3000"), [
    line("1024K", "f1048575") + line(" 1.0M", "f1048576") + line(" 121K", "f123456") + line(" 2.9K", "f3000"), "", 0,
  ]);
  assert.deepEqual(await triple(bash, "ls -l f1024"), [line(" 1024", "f1024"), "", 0]);
});

test("l9b-s7/17-long-two-dirs direct (pending touch, S5)", async () => {
  const bash = new Bash({
    cwd: "/home/user",
    files: {
      "/home/user/banana.txt": "0123456789",
      "/home/user/sub/inner.txt": "inner\n",
      "/home/user/sub/deep/leaf.txt": "leaf\n",
    },
  });
  await touchOld(bash, ["banana.txt", "sub", "sub/deep", "sub/inner.txt", "sub/deep/leaf.txt"]);
  const expected = [
    ".:\ntotal 2\n-rw-r--r-- 1 user user    10 Mar  4  1965 banana.txt\ndrwxr-xr-x 1 user user     0 Mar  4  1965 sub\n" +
    "\nsub:\ntotal 2\ndrwxr-xr-x 1 user user     0 Mar  4  1965 deep\n-rw-r--r-- 1 user user     6 Mar  4  1965 inner.txt\n",
    "", 0,
  ];
  assert.deepEqual(await triple(bash, "ls -l sub ."), expected);
  assert.deepEqual(await triple(bash, "ls -l . sub"), expected);
});

test("l9b-s7/19-operand-classify direct (pending ln, S6)", async () => {
  const bash = new Bash({
    cwd: "/home/user",
    files: {
      "/home/user/banana.txt": "0123456789",
      "/home/user/sub/inner.txt": "inner\n",
      "/home/user/exec.sh": { content: "#!/bin/sh\n", mode: 493 },
    },
  });
  await bash.fs.symlink("banana.txt", "/home/user/link.txt");
  await bash.fs.symlink("sub", "/home/user/dirlink");
  await bash.fs.symlink("exec.sh", "/home/user/execlink");
  await bash.fs.symlink("missing", "/home/user/dangling.txt");
  assert.deepEqual(await triple(bash, "ls -F link.txt dirlink execlink banana.txt exec.sh sub"), [
    "banana.txt\nexec.sh*\nexeclink@\nlink.txt@\n\ndirlink:\ninner.txt\n\nsub:\ninner.txt\n", "", 0,
  ]);
  assert.deepEqual(await triple(bash, "ls -Fd link.txt dirlink execlink"), [
    "dirlink@\nexeclink@\nlink.txt@\n", "", 0,
  ]);
  assert.deepEqual(await triple(bash, "ls -F dangling.txt"), [
    "", "ls: dangling.txt: No such file or directory\n", 2,
  ]);
});

test("l9b-s7/15-recursive-link direct (P-L9b-14)", async () => {
  const bash = await linkShell();
  const r = await bash.exec("ls -R dirlink");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "dirlink:\ndeep\ninner.txt\n\ndirlink/deep:\nleaf.txt\n", "", 0,
  ]);
});
