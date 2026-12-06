// L5 gate 4, slice L5-1: function-call limits, the nameref chain cap and limits inside function bodies.
import assert from "node:assert/strict";
import { test } from "node:test";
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
