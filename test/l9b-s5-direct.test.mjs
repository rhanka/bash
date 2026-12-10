// L9b S5 direct tests for the kept slice after the three-way split (mkdir, rmdir, rm).
// The touch, chmod and mktemp direct tests moved with their commands to follow-up
// branches (see tmp/l9b-s5-touch.patch, tmp/l9b-s5-chmod.patch, tmp/l9b-s5-mktemp.patch).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const HOME = "/home/user";

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rm"] });
  assert.deepEqual(bash.getCommandNames(), ["mkdir", "rm"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
});
