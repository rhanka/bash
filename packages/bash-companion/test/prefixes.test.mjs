import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash, bytesToLatin1, latin1ToBytes } from "./helpers.mjs";

test("nice validates options, handles bare invocation, and passes through", async () => {
  const b = makeBash();
  assert.deepEqual(pick(await b.exec("nice")), { stdout: "0\n", stderr: "", exitCode: 0 });
  assert.deepEqual(pick(await b.exec("nice --")), { stdout: "0\n", stderr: "", exitCode: 0 });
  assert.deepEqual(pick(await b.exec("nice -n 10 echo -n hi")), { stdout: "hi", stderr: "", exitCode: 0 });
  assert.deepEqual(pick(await b.exec("nice -n-5 echo ok")), { stdout: "ok\n", stderr: "", exitCode: 0 });
  assert.deepEqual(pick(await b.exec("nice --adjustment=999 echo clamped")), { stdout: "clamped\n", stderr: "", exitCode: 0 });
  assert.equal((await b.exec("nice --help")).exitCode, 0);
  assert.match((await b.exec("nice --version")).stdout, /^nice /);
  assert.equal((await b.exec("nice -n abc echo no")).exitCode, 125);
  assert.equal((await b.exec("nice -n 10")).exitCode, 125);
  assert.equal((await b.exec("nice -n")).exitCode, 125);
  assert.equal((await b.exec("nice -z echo no")).exitCode, 125);
  assert.equal((await b.exec("nice --unknown echo no")).exitCode, 125);
  assert.equal((await b.exec("nice --help=1")).exitCode, 125);
});

test("nohup passes streams through without creating nohup.out and enforces exit 125", async () => {
  const b = makeBash();
  const r = await b.exec("nohup sh -c 'echo out; echo err >&2; exit 7'");
  assert.equal(r.stdout, "out\n");
  assert.equal(r.stderr, "err\n");
  assert.equal(r.exitCode, 7);
  assert.equal(await b.fs.exists("/home/user/nohup.out"), false);
  assert.equal((await b.exec("nohup")).exitCode, 125);
  assert.equal((await b.exec("nohup -x echo hi")).exitCode, 125);
  assert.equal((await b.exec("nohup --help")).exitCode, 0);
  assert.match((await b.exec("nohup --version")).stdout, /^nohup /);
});

test("ionice validates options and queries /proc/self/status", async () => {
  const b = makeBash({ processInfo: { pid: 42, ppid: 7, uid: 1001, gid: 1001 } });
  assert.equal((await b.exec("ionice")).stdout, "best-effort: prio 4\n");
  assert.equal((await b.exec("ionice -p 42")).stdout, "best-effort: prio 4\n");
  assert.equal((await b.exec("ionice -p 999")).exitCode, 1);
  assert.equal((await b.exec("ionice -u 1001")).exitCode, 0);
  assert.equal((await b.exec("ionice -u 5")).exitCode, 1);
  assert.equal((await b.exec("ionice -c 3 -n 7 -p 42")).exitCode, 0);
  assert.equal((await b.exec("ionice -c idle -t echo ok")).stdout, "ok\n");
  assert.equal((await b.exec("ionice -tc3 echo ok")).stdout, "ok\n");
  assert.equal((await b.exec("ionice -c 9 echo no")).exitCode, 1);
  assert.equal((await b.exec("ionice -c bogus echo no")).exitCode, 1);
  assert.equal((await b.exec("ionice -n 8 echo no")).exitCode, 1);
  assert.equal((await b.exec("ionice -c 3")).exitCode, 1);
  assert.equal((await b.exec("ionice --help")).exitCode, 0);
  assert.match((await b.exec("ionice --version")).stdout, /^ionice /);
});

test("setsid validates options and passes through", async () => {
  const b = makeBash();
  assert.equal((await b.exec("setsid -wcf echo session")).stdout, "session\n");
  assert.equal((await b.exec("setsid --wait --fork --ctty echo ok")).stdout, "ok\n");
  assert.equal((await b.exec("setsid")).exitCode, 1);
  assert.equal((await b.exec("setsid -z echo no")).exitCode, 1);
  assert.equal((await b.exec("setsid --help")).exitCode, 0);
  assert.match((await b.exec("setsid --version")).stdout, /^setsid /);
});

test("prefixes preserve exit codes 126/127, env, quoting, chaining, and discovery", async () => {
  const b = makeBash({ files: { "/home/user/noexec": { content: "#!/bin/bash\n", mode: 0o644 } } });
  assert.equal((await b.exec("nice no_such_cmd")).exitCode, 127);
  assert.equal((await b.exec("nohup no_such_cmd")).exitCode, 127);
  assert.equal((await b.exec("nice /home/user/noexec")).exitCode, 126);
  assert.equal((await b.exec("FOO=bar nice printenv FOO")).stdout, "bar\n");
  assert.equal((await b.exec("unset PATH; nice printenv PATH")).exitCode, 1);
  const q = await b.exec("nice printf '<%s>' 'a b' \"it's\" ''");
  assert.equal(q.stdout, "<a b><it's><>");
  const chain = await b.exec("nice -n 10 nohup ionice -c 3 setsid echo chained");
  assert.equal(chain.stdout, "chained\n");
  assert.equal((await b.exec("which nice nohup ionice setsid")).exitCode, 0);
  assert.equal((await b.exec("command -v nice")).stdout, "/usr/bin/nice\n");
});

test("prefixes preserve binary stdin and stdout", async () => {
  const bytes = new Uint8Array([0, 1, 127, 128, 255, 10]);
  const b = makeBash();
  const r = await b.exec("nice cat", { stdin: bytesToLatin1(bytes), stdinKind: "bytes" });
  assert.equal(r.exitCode, 0);
  assert.deepEqual(latin1ToBytes(r.stdout), bytes);
});

test("prefixes enforce work, output, depth limits and abort signal", async () => {
  const work = makeBash({ executionLimits: { maxCommandCount: 2 } });
  assert.equal((await work.exec("nice sh -c 'true; true; true'")).exitCode, 126);

  const outLim = makeBash({ executionLimits: { maxOutputSize: 8 } });
  assert.equal((await outLim.exec("nice printf 0123456789")).exitCode, 126);

  const depth = makeBash({ executionLimits: { maxExecDepth: 1 } });
  assert.equal((await depth.exec("nice nohup echo deep")).exitCode, 126);

  const b = makeBash();
  const ac = new AbortController();
  ac.abort();
  assert.equal((await b.exec("nice echo aborted", { signal: ac.signal })).exitCode, 124);
});

function pick(r) {
  return { stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode };
}
