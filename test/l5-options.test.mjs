// L5-4 end-to-end JS tests: errexit, pipefail/PIPESTATUS, resumable xtrace/PS4, verbose, noexec,
// allexport, compound-body containment, unwind-boundary matrix, and set/shopt option surfaces.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, defineCommand } from "@sentropic/bash";

const bash = (opts = {}) => new Bash({ executionLimitProfile: "normal", ...opts });

test("errexit basic, exemptions, quirks, and dynamic in_cond across functions", async () => {
  const b = bash();
  assert.deepEqual(await b.exec("set -e; false; echo no").then((r) => [r.exitCode, r.stdout]), [1, ""]);
  assert.deepEqual(await b.exec("set -e; f(){ false; echo in; }; f && echo ok").then((r) => [r.exitCode, r.stdout]), [1, ""]);
  assert.deepEqual(await b.exec("set -e; f(){ false && true; }; f; echo x").then((r) => [r.exitCode, r.stdout]), [0, "x\n"]);
  assert.deepEqual(await b.exec("set -e; f(){ false; echo in; }; if f; then echo ok; fi").then((r) => [r.exitCode, r.stdout]), [0, "in\nok\n"]);
  assert.deepEqual(await b.exec("set -e; x=$(false; echo hi); echo no").then((r) => [r.exitCode, r.stdout, r.env.x]), [1, "", ""]);
});

test("pipefail, PIPESTATUS, negation, and compound non-update", async () => {
  const r = await bash().exec(
    'false | true; echo "$?|${PIPESTATUS[*]}"; set -o pipefail; false | true; echo "$?|${PIPESTATUS[*]}"; ! false | false; echo "$?|${PIPESTATUS[*]}"; { false; }; echo "$?|${PIPESTATUS[*]}"; true | (exit 4) | true; echo "$?|${PIPESTATUS[*]}"',
  );
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "0|1 0\n1|1 0\n0|1 1\n1|1\n4|0 4 0\n", ""]);
});

test("resumable xtrace PS4 suspends across async custom commands and preserves $?", async () => {
  let calls = 0;
  const tag = defineCommand("tag", async () => {
    calls += 1;
    await new Promise((r) => setTimeout(r, 1));
    return { stdout: `T${calls}`, stderr: "", exitCode: 9 };
  });
  const r = await bash({ customCommands: [tag] }).exec(
    "PS4='[$?:$(tag)] '; set -x; (exit 5); echo $?; echo muted 2>/dev/null; echo both 2>&1; set +x",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "5\nmuted\n[0:T4] echo both\nboth\n");
  assert.equal(r.stderr, "[0:T1] exit 5\n[5:T2] echo 5\n[0:T5] set +x\n");
  assert.equal(calls, 5);
});

test("verbose and noexec execution and subshell scoping", async () => {
  const r1 = await bash().exec("set -v; for i in 1 2; do echo $i; done; x=$(echo sub)");
  assert.deepEqual([r1.exitCode, r1.stdout, r1.stderr], [0, "1\n2\n", "for i in 1 2; do echo $i; done\necho $i\necho $i\nx=$(echo sub)\n"]);
  const r2 = await bash().exec("set -n; echo no; set +n; echo still-no");
  assert.deepEqual([r2.exitCode, r2.stdout, r2.stderr], [0, "", ""]);
  assert.match(r2.env.SHELLOPTS, /\bnoexec\b/);
  const r3 = await bash().exec("(set -n; echo skip); echo after:$?");
  assert.deepEqual([r3.exitCode, r3.stdout], [0, "after:0\n"]);
});

test("allexport marks scalar, for-loop, default-assign, and arithmetic vars exported", async () => {
  const r = await bash().exec(
    'set -a; s=1; for f in 2; do :; done; : ${p:=3}; (( n = 4 )); echo "${s@a}|${f@a}|${p@a}|${n@a}"',
  );
  assert.deepEqual([r.exitCode, r.stdout, r.stderr], [0, "x|x|x|x\n", ""]);
});

test("compound-body containment for Nounset and PosixFatal vs uncontained top level", async () => {
  const b = bash();
  const r1 = await b.exec("set -u; { echo $u1; echo no; }; echo a:$?; for i in 1; do echo $u2; done; echo b:$?; (echo $u3); echo c:$?");
  assert.deepEqual([r1.exitCode, r1.stdout, r1.stderr], [0, "a:1\nb:1\nc:1\n", "u1: unbound variable\nu2: unbound variable\nu3: unbound variable\n"]);
  const r2 = await b.exec("set -o posix; { set -o bogus; echo nope; }; echo p:$?");
  assert.deepEqual([r2.exitCode, r2.stdout, r2.stderr], [0, "p:1\n", "posix fatal error\n"]);
  const r3 = await b.exec("set -o posix; set -o bogus; echo unreachable");
  assert.equal(r3.exitCode, 1);
  assert.equal(r3.stdout, "");
  assert.match(r3.stderr, /^bash: set: bogus: invalid option name\n/);
});

test("unwind-boundary matrix stops Readonly, ParamExit, and POSIX special fn-def at subshell/stage", async () => {
  const b = bash();
  const r1 = await b.exec("readonly RO=1; (RO=2; echo no); echo sub:$?; { RO=2; echo no; } | cat; echo pipe:$?");
  assert.deepEqual([r1.exitCode, r1.stdout, r1.stderr], [0, "sub:1\npipe:0\n", "bash: RO: readonly variable\nbash: RO: readonly variable\n"]);
  const r2 = await b.exec("(echo ${missing:?err}; echo no); echo sub:$?");
  assert.deepEqual([r2.exitCode, r2.stdout, r2.stderr], [0, "sub:1\n", "bash: err\n"]);
  const r3 = await b.exec("(set -o posix; eval() { :; }; echo no); echo sub:$?");
  assert.equal(r3.exitCode, 0);
  assert.equal(r3.stdout, "sub:2\n");
  assert.match(r3.stderr, /`eval': is a special builtin\n/);
});

test("set and shopt complete option surfaces, listings, and xpg_echo", async () => {
  const b = bash();
  const r1 = await b.exec("set -o vi; shopt -o -p vi emacs; set -o emacs; shopt -o -p vi emacs; set -o history; echo h:$?");
  assert.equal(r1.stdout, "set -o vi\nset +o emacs\nset +o vi\nset -o emacs\nh:1\n");
  assert.match(r1.stderr, /^bash: set: history: invalid option name\n/);
  const r2 = await b.exec("shopt -o history nolog");
  assert.deepEqual([r2.exitCode, r2.stdout, r2.stderr], [1, "history\t\toff\nnolog\t\toff\n", ""]);
  const r3 = await b.exec("shopt -s xpg_echo; echo 'a\\tb'");
  assert.deepEqual([r3.exitCode, r3.stdout], [0, "a\tb\n"]);
});
