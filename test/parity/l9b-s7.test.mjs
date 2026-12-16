// L9b S7 parity replay (ls) + direct Group D assertions (cases 12 and 15).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { compare, formatDiffs } from "../../harness/parity/compare.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L9BS7_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences },
  cases: {
    "l9b-s7/12-long-links": "P-L9b-15",
    "l9b-s7/15-recursive-link": "P-L9b-14",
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

async function assertDivergence(name, expectedChanges) {
  const caseSpec = JSON.parse(readFileSync(path(`../cases/l9b-s7/${name}.case.json`), "utf8"));
  const snapshot = JSON.parse(readFileSync(path(`../cases/l9b-s7/${name}.snap.json`), "utf8"));
  const strict = { steps: snapshot.steps, fs: snapshot.fs };
  const replay = await runCase(sentropic, caseSpec);
  assert.equal(replay.outcome, "ok", JSON.stringify(replay.defect));

  const expected = structuredClone(strict);
  for (const [step, change] of expectedChanges) {
    Object.assign(expected.steps[step], change);
    if (change.exitCode !== undefined) expected.steps[step].env["?"] = String(change.exitCode);
  }
  const actualDiffs = compare(expected, replay.result);
  assert.equal(actualDiffs.length, 0, formatDiffs(actualDiffs));
  assert.deepEqual(compare(strict, replay.result), compare(strict, expected));
  assert.notDeepEqual(strict, expected);
}

test("l9b-s7/12-long-links direct (P-L9b-15)", () => assertDivergence("12-long-links", [
  [2, { stdout:
    "total 6\n" +
    "-rw-r--r-- 1 user user    10 Mar  4  1965 banana.txt\n" +
    "-rw-r--r-- 1 user user     0 Jan  1 00:00 dangling.txt\n" +
    "drwxr-xr-x 1 user user     0 Mar  4  1965 dirlink\n" +
    "-rw-r--r-- 1 user user    10 Mar  4  1965 link.txt\n" +
    "drwxr-xr-x 1 user user     0 Mar  4  1965 sub\n" +
    "---------- 1 user user     2 Jan  1 00:00 zero.txt\n"
  }],
  [5, { stdout: "---------- 1 user user     2 Jan  1 00:00 zero.txt\n" }],
]));

async function triple(bash, script) {
  const r = await bash.exec(script);
  return [r.stdout, r.stderr, r.exitCode];
}

async function touchOld(bash, paths) {
  for (const p of paths) await bash.fs.utimes(`/home/user/${p}`, OLD, OLD);
}

test("l9b-s7/10-long-files direct", async () => {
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

test("l9b-s7/11-long-human direct", async () => {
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

test("l9b-s7/17-long-two-dirs direct", async () => {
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

test("l9b-s7/19-operand-classify direct", async () => {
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

test("l9b-s7/15-recursive-link direct (P-L9b-14)", () => assertDivergence("15-recursive-link", [
  [1, {
    stdout: "dirlink:\ndeep\ninner.txt\n\ndirlink/deep:\nleaf.txt\n",
    stderr: "",
    exitCode: 0,
  }],
]));
