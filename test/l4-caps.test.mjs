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

const nest = (wrap, n) => {
  let s = "echo x";
  for (let i = 0; i < n; i++) s = wrap(s);
  return s;
};
const files = "for i in 1 2 3 4 5 6; do : > /f$i; done; ";

const CASES = [
  ["maxStringLength", '"$x$x"', 'x=aaaaa; y="$x$x"', { maxStringLength: 8 }],
  ["maxStringLength", "${v//a/bbbb}", "v=aaa; y=${v//a/bbbb}", { maxStringLength: 8 }],
  ["maxStringLength", "$(...)", "y=$(echo aaaaaaaaaaaa)", { maxStringLength: 8 }],
  ["maxStringLength", "a[0]=...", "a[0]=aaaaaaaaaaaaa", { maxStringLength: 8 }],
  ["maxArrayElements", "a=(...)", "a=(1 2 3 4 5 6)", { maxArrayElements: 4 }],
  ["maxArrayElements", "IFS splitting", 'x="1 2 3 4 5 6"; echo $x', { maxArrayElements: 4 }],
  ["maxArrayElements", "glob expansion", `${files}echo /f*`, { maxArrayElements: 4 }],
  ["maxBraceExpansionResults", "{1..100}{1..100}", "echo {1..100}{1..100}", { maxBraceExpansionResults: 1000 }],
  ["maxGlobOperations", "directory globbing", `${files}echo /f*`, { maxGlobOperations: 3 }],
  ["maxGlobOperations", "> 5 ** segments", "shopt -s globstar; echo /**/**/**/**/**/**/x", {}],
  ["maxSubstitutionDepth", "51-deep $(...)", nest((s) => `echo $(${s})`, 51), {}],
  ["maxSubstitutionDepth", "51-deep <(...)", nest((s) => `cat <(${s})`, 51), {}],
  ["maxFileDescriptors", "55 concurrent <(true)", `cat ${Array(55).fill("<(true)").join(" ")}`, {}],
  ["maxLoopIterations", "for ((;;))", "for ((;;)); do :; done", { maxLoopIterations: 10 }],
];

for (const [limit, label, script, executionLimits] of CASES) {
  test(`l4 caps: ${limit} on ${label} exits 126 and the shell stays usable`, async () => {
    const { bash, last } = probed(executionLimits);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, r.stderr);
    assert.equal(last.status, "limit-exceeded");
    assert.equal(last.limit, limit);
    assert.notEqual(r.stderr, "");
    const alive = await bash.exec('a=(x y); v=ok; echo "alive ${a[1]} $v"');
    assert.equal(alive.stdout, "alive y ok\n");
    assert.equal(alive.exitCode, 0);
  });
}

test("l4 caps: 54 concurrent <(true) stay within the process substitution cap", async () => {
  const r = await probed().bash.exec(`cat ${Array(54).fill("<(true)").join(" ")}; echo ok`);
  assert.equal(r.stdout, "ok\n");
});

test("l4 caps: a 101-deep arithmetic indirection chain is a recoverable error", async () => {
  const chain = Array.from({ length: 101 }, (_, i) => `v${i}=v${i + 1}`).join("; ") + "; v101=1; echo $((v0))";
  const r = await probed().bash.exec(chain);
  assert.equal(r.exitCode, 1);
  assert.equal(r.stderr, "bash: maximum variable indirection depth exceeded\n");
});

test("l4 caps: an extglob global replace on 64 KiB stays bounded by the work limit", async () => {
  const { bash, last } = probed();
  const t = performance.now();
  const r = await bash.exec("shopt -s extglob; x=ab; for ((i=0;i<15;i++)); do x=$x$x; done; y=${x//@(ab|a*([^q])Z)/Q}");
  const ms = performance.now() - t;
  assert.equal(r.exitCode, 126);
  assert.equal(last.limit, "maxWorkUnits");
  assert.ok(ms < 10_000, `${ms} ms`);
  assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
});
