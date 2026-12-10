// L9b S5 direct tests for the kept slice after the splits (mkdir, rmdir, rm).
// The touch, chmod and mktemp direct tests moved with their commands to
// follow-up branches (see the patches under tmp/).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const HOME = "/home/user";

test("restricted shell with new names only", async () => {
  const bash = new Bash({ cwd: HOME, commands: ["mkdir", "rmdir", "rm"] });
  assert.deepEqual(bash.getCommandNames(), ["mkdir", "rm", "rmdir"]);
  const r = await bash.exec("mkdir made");
  assert.equal(r.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), true);
  const gone = await bash.exec("rmdir made");
  assert.equal(gone.exitCode, 0);
  assert.equal(await bash.fs.exists("/home/user/made"), false);
});
