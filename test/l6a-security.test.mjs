// L6a-2 security suite: adversarial `unset` operands stay bounded and never leak scope state.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

const run = (script) => new Bash({ executionLimitProfile: "normal" }).exec(script).then((r) => [r.stdout, r.stderr, r.exitCode]);

test("unset subscripts beyond MAX_SAFE_INT and negative overflow are rejected without effect", async () => {
  const [out, err, code] = await run("a=(x y); unset 'a[99999999999999999999999]' 'a[-99999999999999999999]'; echo \"${#a[@]}\"");
  assert.deepEqual([out, code], ["2\n", 0]);
  assert.equal(err.split("\n").filter(Boolean).length, 2);
});

test("unset in a subshell never changes the parent scope", async () => {
  assert.deepEqual(await run("x=1; f(){ local x=2; (unset x); echo \"in:$x\"; }; f; (unset x); echo \"out:$x\""), ["in:2\nout:1\n", "", 0]);
});

test("repeated cross-frame unset of the same name stays consistent", async () => {
  const script = "x=G; w(){ unset x; unset x; }; f(){ local x=1; w; local x=2; w; }; for i in 1 2 3 4 5; do f; done; echo \"[${x-u}]\"";
  assert.deepEqual(await run(script), ["[u]\n", "", 0]);
});

test("malformed unset operands cannot crash the shell", async () => {
  const [out, , code] = await run("unset 'a[' ']' '[]' '' 'a[]' 'a[1' ; echo done");
  assert.deepEqual([out, code], ["done\n", 0]);
});
