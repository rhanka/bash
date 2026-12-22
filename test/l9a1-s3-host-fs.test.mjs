// `sort -o FILE` write failures on host filesystems (spec L9a-1 section 5.3.2): the message names the cause,
// the status is 1, stdout is empty and no file changes.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as fs from "node:fs";
import { join } from "node:path";
import { Bash, OverlayFs, ReadWriteFs } from "../host/index.js";
import { scratch } from "./helpers.mjs";

const INPUT = "b\na\n";

async function fixture(run) {
  const dir = scratch("test-sort-output");
  const root = join(dir, "root");
  fs.mkdirSync(join(root, "dir"), { recursive: true });
  fs.writeFileSync(join(root, "f"), INPUT);
  try {
    await run(root);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

async function fails(shell, script, stderr) {
  const got = await shell.exec(script);
  assert.deepEqual([got.stdout, got.stderr, got.exitCode], ["", stderr, 1], script);
}

function untouched(root) {
  assert.deepEqual(fs.readdirSync(root).sort(), ["dir", "f"]);
  assert.deepEqual(fs.readdirSync(join(root, "dir")), []);
  assert.equal(fs.readFileSync(join(root, "f"), "utf8"), INPUT);
}

test("sort -o on ReadWriteFs names a directory target and a non-directory parent", () => fixture(async (root) => {
  const shell = new Bash({ fs: new ReadWriteFs({ root }), cwd: "/" });
  await fails(shell, "sort -o dir f", "sort: dir: Is a directory\n");
  await fails(shell, "sort -o f/x f", "sort: f/x: Not a directory\n");
  untouched(root);
}));

test("sort -o on ReadWriteFs reports a read-only file as permission denied", {
  skip: process.getuid?.() === 0 ? "root bypasses file modes" : false,
}, () => fixture(async (root) => {
  fs.chmodSync(join(root, "f"), 0o444);
  const shell = new Bash({ fs: new ReadWriteFs({ root }), cwd: "/" });
  await fails(shell, "sort -o f f", "sort: f: Permission denied\n");
  untouched(root);
}));

test("sort -o on a read-only OverlayFs reports permission denied", () => fixture(async (root) => {
  const shell = new Bash({ fs: new OverlayFs({ root, mountPoint: "/m", readOnly: true }), cwd: "/m" });
  await fails(shell, "sort -o f f", "sort: f: Permission denied\n");
  await fails(shell, "sort -o new f", "sort: new: Permission denied\n");
  untouched(root);
}));

test("sort read failures keep the fixed text on host filesystems", () => fixture(async (root) => {
  const shell = new Bash({ fs: new ReadWriteFs({ root }), cwd: "/" });
  await fails(shell, "sort -o out dir", "sort: dir: No such file or directory\n");
  await fails(shell, "sort -o out missing", "sort: missing: No such file or directory\n");
  untouched(root);
}));
