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

test("l9b-s7/15-recursive-link direct (P-L9b-14)", async () => {
  const bash = await linkShell();
  const r = await bash.exec("ls -R dirlink");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], [
    "dirlink:\ndeep\ninner.txt\n\ndirlink/deep:\nleaf.txt\n", "", 0,
  ]);
});
