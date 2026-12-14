// L6a-2 security suite: adversarial `unset` operands stay bounded and never leak scope state.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, MountableFs, defineCommand } from "@sentropic/bash";
import { bash as kernelBash } from "./kt.mjs";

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
  const bash = kernelBash({}, { onHostCall: () => assert.fail("symlink lookup emitted a host call") });
  await bash.fs.symlink("loop", "/loop");
  const r = await bash.exec(". /loop; echo $?");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\n", "bash: /loop: No such file or directory\n", 0]);
});

test("source maps host read failures and executable scripts retain permission errors", async () => {
  const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 493, size: 1, mtime: new Date(0) });
  for (const code of ["EACCES", "ELOOP", "EIO"]) {
    const hostFs = {
      stat, lstat: stat, exists: async () => true, readdir: async () => ["p"],
      readFileBuffer: async () => { throw Object.assign(new Error(code), { code }); },
    };
    const fs = new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: hostFs }] });
    const bash = new Bash({ fs });
    const r = await bash.exec(". /mounted/p; echo $?");
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\n", "bash: /mounted/p: No such file or directory\n", 0], code);
    if (code === "EACCES") {
      const child = await bash.exec("/mounted/p");
      assert.deepEqual([child.stdout, child.stderr, child.exitCode], ["", "bash: /mounted/p: Permission denied\n", 126]);
    }
  }
});

test("runtime source limits apply to host content even when the reported file size is small", async () => {
  const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 493, size: 1, mtime: new Date(0) });
  const hostFs = {
    stat, lstat: stat, exists: async () => true, readdir: async () => ["p"],
    readFileBuffer: async () => Buffer.from("echo " + "x".repeat(100_000)),
  };
  const reads = [];
  const bash = kernelBash({
    fs: new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: hostFs }] }),
    executionLimitProfile: "normal",
    executionLimits: { maxStringLength: 64 },
  }, { onHostCall: req => {
    for (const op of req.val.ops ?? []) if (op.tag === "read-file") reads.push(op.val.len);
  } });
  for (const [script, subject] of [[". /mounted/p", "source"], ["/mounted/p", "/mounted/p"]]) {
    const r = await bash.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", `bash: ${subject}: string length limit exceeded (64 bytes)\n`, 126]);
  }
  assert.deepEqual(reads, [65, 65]);
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});

test("an executable host script is capped on its bytes, never on the size its mount reports", async () => {
  const mount = (body) => {
    const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 493, size: 1_000_000, mtime: new Date(0) });
    return { stat, lstat: stat, exists: async () => true, readdir: async () => ["p"], readFileBuffer: async () => Buffer.from(body) };
  };
  const short = kernelBash({ fs: new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: mount("echo host\n") }] }), executionLimitProfile: "normal", executionLimits: { maxSourceBytes: 64 } });
  assert.deepEqual(await short.exec("/mounted/p; echo rc:$?").then((r) => [r.stdout, r.stderr, r.exitCode]), ["host\nrc:0\n", "", 0]);
  const long = kernelBash({ fs: new MountableFs({ mounts: [{ mountPoint: "/mounted", filesystem: mount("echo " + "x".repeat(100)) }] }), executionLimitProfile: "normal", executionLimits: { maxSourceBytes: 64 } });
  assert.deepEqual(await long.exec("/mounted/p").then((r) => [r.stdout, r.stderr, r.exitCode]), ["", "bash: /mounted/p: script input size limit exceeded (64 bytes)\n", 126]);
});

test("builtin never dispatches to a colliding custom command", async () => {
  const caller = defineCommand("caller", () => assert.fail("builtin dispatched the custom command"));
  const bash = kernelBash({ customCommands: [caller] }, {
    onHostCall: () => assert.fail("builtin emitted a host call"),
  });
  const r = await bash.exec("builtin caller");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "bash: caller: command not found\n", 127]);
});

test("stream reads do not request clocks or sleep for timeouts", async () => {
  const calls = [];
  const bash = kernelBash({}, { onHostCall: req => calls.push(req.tag) });
  const r = await bash.exec("{ read -t 0 a; read -t Infinity b; echo \"[$a][$b]\"; } <<< ok");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["[][ok]\n", "", 0]);
  assert.deepEqual(calls, []);
});

test("read and mapfile refresh host data at the committed offset", async () => {
  const stat = async () => ({ isFile: true, isDirectory: false, isSymbolicLink: false, mode: 420, size: 14, mtime: new Date(0) });
  let reads = 0;
  const filesystem = {
    stat, lstat: stat, exists: async () => true,
    readFileBuffer: async () => Buffer.from(++reads === 1 ? "old\nold\nold\n" : "one\ntwo\nthree\n"),
  };
  const offsets = [];
  const fs = new MountableFs({ mounts: [{ mountPoint: "/mnt", filesystem }] });
  const bash = kernelBash({ fs }, { onHostCall: req => {
    for (const op of req.val.ops ?? []) if (op.tag === "read-file") offsets.push([Number(op.val.offset), op.val.len]);
  } });
  const r = await bash.exec("exec 3<>/mnt/f; read -u3 a; mapfile -t -n 1 -u 3 b; read -u3 c; echo \"$a|${b[0]}|$c\"");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["one|two|three\n", "", 0]);
  assert.deepEqual(offsets.slice(-3).map(([offset]) => offset), [0, 4, 8]);
  assert.ok(offsets.slice(-3).every(([, len]) => len <= 65_536));
});

test("stream variable names stay ordinary keys on a null prototype", async () => {
  const r = await new Bash().exec("read __proto__ constructor prototype toString valueOf <<< 'a b c d e'");
  assert.equal(Object.getPrototypeOf(r.env), null);
  assert.deepEqual(["__proto__", "constructor", "prototype", "toString", "valueOf"].map(key => r.env[key]), ["a", "b", "c", "d", "e"]);
});

test("an executable child script never sees nor leaks the completion registry (V82)", async () => {
  const files = {
    "/k": "complete -p parent; echo in:$?\ncomplete -W kidkid kid; complete -p kid; echo in:$?\n",
  };
  const bash = new Bash({ executionLimitProfile: "normal", files });
  const r = await bash.exec(
    "complete -W 'one two' parent; chmod +x /k; /k; echo rc:$?; complete -p parent; echo out:$?; complete -p kid; echo out:$?",
  );
  assert.deepEqual(
    [r.stdout, r.stderr, r.exitCode],
    [
      "in:1\ncomplete -W kidkid kid\nin:0\nrc:0\ncomplete -W 'one two' parent\nout:0\nout:1\n",
      "complete: parent: no completion specification\ncomplete: kid: no completion specification\n",
      0,
    ],
  );
});
