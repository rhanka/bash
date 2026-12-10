// L9b S5 direct tests for the kept slice after the splits (mkdir, rm).
// The rmdir, touch and mktemp direct tests moved with their commands to
// follow-up branches (see the patches under tmp/). The chmod follow-up
// (branch feat/l9b-s5d-chmod) adds its direct tests below.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const HOME = "/home/user";

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rm", "chmod"] });
  assert.deepEqual(bash.getCommandNames(), ["chmod", "mkdir", "rm"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
});

test("chmod octal and symbolic modes through fs.stat", async () => {
  const bash = new Bash({
    cwd: HOME,
    files: { "/home/user/f.txt": { content: "x\n", mode: 0o644 }, "/home/user/d/g.txt": "y\n" },
  });
  assert.equal((await bash.exec("chmod 600 f.txt")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o600);
  assert.equal((await bash.exec("chmod u+x f.txt")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o700);
  assert.equal((await bash.exec("chmod -R 640 d")).exitCode, 0);
  assert.equal((await bash.fs.stat("/home/user/d")).mode, 0o640);
  assert.equal((await bash.fs.stat("/home/user/d/g.txt")).mode, 0o640);
  const bad = await bash.exec("chmod 999 f.txt");
  assert.deepEqual([bad.stdout, bad.stderr, bad.exitCode], ["", "chmod: invalid mode: '999'\n", 1]);
  assert.equal((await bash.fs.stat("/home/user/f.txt")).mode, 0o700);
});
