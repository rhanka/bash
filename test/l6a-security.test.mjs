// L6a-2 security suite: adversarial `unset` operands stay bounded and never leak scope state.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, MountableFs } from "@sentropic/bash";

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

test("source reports cyclic in-VFS links as missing", async () => {
  const bash = new Bash();
  await bash.fs.symlink("loop", "/loop");
  const r = await bash.exec(". /loop; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\n", "bash: /loop: No such file or directory\n", 0]);
});

test("source maps host read failures and executable scripts retain permission errors", async () => {
  const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 493, size: 1, mtime: new Date(0) });
  const hostFs = {
    stat, lstat: stat, exists: async () => true, readdir: async () => ["p"],
    readFileBuffer: async () => { throw Object.assign(new Error("EACCES"), { code: "EACCES" }); },
  };
  const bash = new Bash({ fs: new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: hostFs }] }) });
  const r = await bash.exec(". /mounted/p; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\n", "bash: /mounted/p: No such file or directory\n", 0]);
  const child = await bash.exec("/mounted/p");
  assert.deepEqual([child.stdout, child.stderr, child.exitCode], ["", "bash: /mounted/p: Permission denied\n", 126]);
});

test("runtime source limits apply to host content even when the reported file size is small", async () => {
  const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 493, size: 1, mtime: new Date(0) });
  const hostFs = {
    stat, lstat: stat, exists: async () => true, readdir: async () => ["p"],
    readFileBuffer: async () => Buffer.from("echo " + "x".repeat(500)),
  };
  const bash = new Bash({
    fs: new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: hostFs }] }),
    executionLimitProfile: "normal",
    executionLimits: { maxSourceBytes: 32 },
  });
  for (const [script, subject] of [[". /mounted/p", "source"], ["/mounted/p", "/mounted/p"]]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", `bash: ${subject}: script input size limit exceeded (32 bytes)\n`, 126]);
  }
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});
