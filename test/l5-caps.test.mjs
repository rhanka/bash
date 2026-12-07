// L5 gate 4, slice L5-1: function-call limits, the nameref chain cap and limits inside function bodies.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, MountableFs } from "@sentropic/bash";
import { bash as ktBash } from "./kt.mjs";

/** A test-kernel Bash recording the status and limit name of the last finished run. */
function probed(executionLimits = {}) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const original = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const result = original.apply(this, args);
          if (result.tag === "done") Object.assign(last, { status: result.val.status, limit: result.val.limitName });
          return result;
        };
      }
    },
  };
  return { bash: ktBash({ executionLimitProfile: "normal", executionLimits }, hooks), last };
}

const depth = (f, cap) => `bash: ${f}: maximum recursion depth (${cap}) exceeded, increase executionLimits.maxCallDepth\n`;
let chain = "v0=end; ";
for (let i = 1; i <= 101; i++) chain += `declare -n v${i}=v${i - 1}; `;

const CASES = [
  ["self recursion", "f() { f; }; f", { maxCallDepth: 30 }, 126, "maxCallDepth", depth("f", 30)],
  ["mutual recursion", "a() { b; }; b() { a; }; a", { maxCallDepth: 30 }, 126, "maxCallDepth", depth("a", 30)],
  ["output before the cap", "f(){ echo -n .; f; }; f; echo unreachable", { maxCallDepth: 20 }, 126, "maxCallDepth", depth("f", 20), ".".repeat(20)],
  ["a 101-link nameref chain", `${chain}v101=x`, {}, 1, undefined, "bash: v101: circular name reference\n"],
  ["maxLoopIterations in a function", "f() { local i=0; while :; do :; done; }; f", { maxLoopIterations: 50 }, 126, "maxLoopIterations"],
  ["maxCommandCount in a function", "f() { local x; for ((;;)); do :; done; }; f", { maxCommandCount: 50 }, 126, "maxCommandCount"],
  ["BASH_REMATCH exceeding maxArrayElements (row 10)", "p='(a)(b)(c)(d)'; [[ abcd =~ $p ]]; echo unreachable", { maxArrayElements: 3 }, 126, "maxArrayElements", "bash: array element limit exceeded (3)\n", ""],
  ["[[ $(...) -eq 0 ]] propagates maxLoopIterations", "[[ $(while :; do :; done) -eq 0 ]]; echo unreachable", { maxLoopIterations: 10 }, 126, "maxLoopIterations", undefined, ""],
  ["[[ $((...)) -eq 0 ]] propagates maxWorkUnits", `[[ $((${"1+".repeat(500)}0)) -eq 500 ]]; echo unreachable`, { maxWorkUnits: 200 }, 126, "maxWorkUnits", undefined, ""],
  ["extglob depth above maxCallDepth is non-match (V10)", "shopt -s extglob; case a in @(@(@(@(@(a)))))) echo m;; *) echo none;; esac; [[ a == @(@(@(@(@(a))))) ]]; echo $?", { maxCallDepth: 3 }, 0, undefined, "", "none\n1\n"],
  ["maxFileDescriptors on exec 3> + : 4> (Case 42)", "exec 3>/held; : 4>/excess; printf after", { maxFileDescriptors: 1 }, 126, "maxFileDescriptors", "bash: too many open file descriptors (max 1)\n", ""],
  ["fd bound >= u32::MAX fails cleanly without file (V19)", "exec 4294967295>/max; echo s:$?; [[ ! -e /max ]] && echo clean", {}, 0, undefined, "bash: 4294967295: Bad file descriptor\n", "s:1\nclean\n"],
  ["< input snapshot exceeding maxInputBytes", "printf '0123456789abcdef' >/big; cat </big; echo unreachable", { maxInputBytes: 8 }, 126, "maxInputBytes", "bash: stdin size limit exceeded (8 bytes)\n", ""],
  ["<> snapshot exceeding maxInputBytes", "printf '0123456789abcdef' >/big; exec 3<>/big; echo unreachable", { maxInputBytes: 8 }, 126, "maxInputBytes", "bash: stdin size limit exceeded (8 bytes)\n", ""],
  ["{v}> loop hitting maxFileDescriptors", "exec {a}>/a; exec {b}>/b; echo unreachable", { maxFileDescriptors: 1 }, 126, "maxFileDescriptors", "bash: too many open file descriptors (max 1)\n", ""],
  ["FUNCNAME exceeding maxArrayElements", 'f(){ local n=$1; if [ $n -gt 0 ]; then f $((n-1)); else echo "${FUNCNAME[@]}"; fi; }; f 6', { maxCallDepth: 20, maxArrayElements: 5 }, 126, "maxArrayElements", "bash: array element limit exceeded (5)\n"],
  ["PIPESTATUS stage count exceeding maxArrayElements", "true | true | true | true", { maxArrayElements: 3 }, 126, "maxArrayElements", "bash: array element limit exceeded (3)\n", ""],
  ["PS4 expansion hitting maxSubstitutionDepth", "PS4='$(echo $(echo deep)) '; set -x; echo hi", { maxSubstitutionDepth: 1 }, 126, "maxSubstitutionDepth", undefined, ""],
  ["PS4 expansion hitting maxWorkUnits", `PS4='$((${"1+".repeat(500)}0)) '; set -x; echo hi`, { maxWorkUnits: 200 }, 126, "maxWorkUnits", undefined, ""],
  ["set -- exceeding maxArrayElements", "set -- a b c d", { maxArrayElements: 3 }, 126, "maxArrayElements", "bash: expanded argument element limit exceeded (3)\n", ""],
];

for (const [label, script, limits, exitCode, limit, stderr, stdout] of CASES) {
  test(`l5 caps: ${label} gives exit ${exitCode} and the shell stays usable`, async () => {
    const { bash, last } = probed(limits);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, exitCode, r.stderr);
    assert.equal(last.limit, limit);
    assert.equal(last.status, limit ? "limit-exceeded" : "completed");
    if (stderr !== undefined) assert.equal(r.stderr, stderr);
    if (stdout !== undefined) assert.equal(r.stdout, stdout);
    const alive = await bash.exec("f() { local v=alive; echo $v; }; f");
    assert.equal(alive.stdout, "alive\n");
    assert.equal(alive.exitCode, 0);
  });
}

test("l5 caps: opts.args exceeding maxArrayElements gives exit 126 and the shell stays usable", async () => {
  const { bash, last } = probed({ maxArrayElements: 5 });
  const r = await bash.exec("echo ok", { args: ["1", "2", "3", "4", "5", "6"] });
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxArrayElements");
  assert.equal(last.status, "limit-exceeded");
  assert.equal(r.stderr, "bash: expanded argument element limit exceeded (5)\n");
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});

test("l5 caps: local restore_credit exhaustion under tight maxLiveBytes keeps caller variables intact", async () => {
  const { bash, last } = probed({ maxLiveBytes: 16_384, maxWorkUnits: 1e9, maxCommandCount: 1e9 });
  const pad = "x=$(printf '%02048d' 0); ";
  const r = await bash.exec(`${pad}f() { local a=$x$x$x; local b=$x$x$x; local keep; }; f`, { env: { keep: "outer" } });
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxLiveBytes");
  assert.equal(last.status, "limit-exceeded");
  assert.equal(r.env.keep, "outer");
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});

test("l5 caps: prefix undo_credit exhaustion under tight maxLiveBytes keeps echo alive working", async () => {
  const { bash, last } = probed({ maxLiveBytes: 8_192, maxWorkUnits: 1e9, maxCommandCount: 1e9 });
  const pad = "x=$(printf '%04096d' 0); ";
  for (const script of [
    `${pad}a=1; f(){ :; }; a=2 f >out`,
    `${pad}a=1; f(){ :; }; a=2 b=3 c=4 d=5 f >out`,
  ]) {
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, r.stderr);
    assert.equal(last.limit, "maxLiveBytes");
    assert.equal(last.status, "limit-exceeded");
    const alive = await bash.exec("echo alive");
    assert.equal(alive.exitCode, 0, alive.stderr);
    assert.equal(alive.stdout, "alive\n");
  }
});

test("l5 caps (L5-3b): 5000-variable local restore succeeds under tight maxLiveBytes (B8)", async () => {
  const env = Object.fromEntries(Array.from({ length: 5000 }, (_, i) => [`v${String(i).padStart(4, "0")}`, "orig"]));
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 1e9, maxCommandCount: 1e9 } });
  const r = await bash.exec("f() { local v0000=in v2500=mid v4999=end; echo $v0000:$v2500:$v4999; }; f; echo $v0000:$v2500:$v4999", { env });
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["in:mid:end\norig:orig:orig\n", "", 0]);
});

test("l5 caps (L5-3b): host-mount < and <> enforce maxInputBytes and maxLiveBytes and stay reusable", async () => {
  const backing = new InMemoryFs({ "/big": "x".repeat(4096) });
  const hostFs = {
    readFileBuffer: (p) => backing.readFileBuffer(p),
    writeFile: (p, d) => backing.writeFile(p, d),
    appendFile: (p, d) => backing.appendFile(p, d),
    stat: (p) => backing.stat(p),
    lstat: (p) => backing.lstat(p),
    readdir: (p) => backing.readdir(p),
    exists: (p) => backing.exists(p),
  };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] });
  const bash = new Bash({ fs, executionLimitProfile: "normal", executionLimits: { maxInputBytes: 64 } });
  for (const script of ["cat </m/big", "exec 3<>/m/big", "x=$(</m/big)"]) {
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, script);
    assert.match(r.stderr, /stdin size limit exceeded \(64 bytes\)/);
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
  }
});
