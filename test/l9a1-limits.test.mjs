// L9a-1 gate 5: grep S1 limits, no partial stdout, instance reuse, and S9 ReDoS resistance.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { bash as ktBash } from "./kt.mjs";

const BIG = "ab ab\n".repeat(40);
const BASE_FILES = { "/w/big.txt": BIG, "/w/a.txt": "foo\nbar\nbaz\n", "/w/pats.txt": "foo\nbar\n" };

function probed(executionLimits, files = BASE_FILES) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const orig = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const res = orig.apply(this, args);
          if (res.tag === "done") Object.assign(last, { status: res.val.status, limit: res.val.limitName });
          return res;
        };
      }
    },
  };
  return { bash: ktBash({ cwd: "/w", files, executionLimits }, hooks), last };
}

test("grep S1 command limits fail with 126, limit name, no partial output, and keep shell usable", async () => {
  const cases = [
    ["line limit", { maxArrayElements: 12 }, "echo before; grep ab big.txt; echo after", "maxArrayElements", "bash: search: line limit exceeded (12)\n"],
    ["pattern count limit", { maxArrayElements: 12 }, "echo before; grep -f big.txt a.txt; echo after", "maxArrayElements", "bash: grep: array element limit exceeded (12)\n"],
    ["result limit", { maxArrayElements: 80, maxLoopIterations: 1000 }, "echo before; grep -o '[ab]' big.txt; echo after", "maxArrayElements", "bash: search: result limit exceeded (80)\n"],
    ["matching work limit", { maxLoopIterations: 2, maxArrayElements: 1000 }, "echo before; grep ab big.txt; echo after", "maxLoopIterations", "bash: search: matching work limit exceeded (20)\n"],
    ["output size limit", { maxOutputSize: 100 }, "echo before; grep ab big.txt; echo after", "maxOutputSize", "bash: pipeline: total output size exceeded (>100 bytes), increase executionLimits.maxOutputSize\n"],
  ];
  for (const [label, executionLimits, script, expectedLimit, expectedErr] of cases) {
    const { bash, last } = probed(executionLimits);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, label);
    assert.equal(last.status, "limit-exceeded", label);
    assert.equal(last.limit, expectedLimit, label);
    assert.equal(r.stdout, "before\n", label);
    assert.equal(r.stderr, expectedErr, label);
    const next = await bash.exec("echo ok");
    assert.deepEqual([next.stdout, next.stderr, next.exitCode], ["ok\n", "", 0], `${label} reuse`);
  }
});

test("allowed side of each limit and prefilter skip pass cleanly", async () => {
  const b1 = new Bash({ cwd: "/w", files: BASE_FILES, executionLimits: { maxArrayElements: 100 } });
  assert.equal((await b1.exec("grep -c ab big.txt")).stdout, "40\n");
  assert.equal((await b1.exec("grep -c -f pats.txt a.txt")).stdout, "2\n");

  const b2 = new Bash({ cwd: "/w", files: BASE_FILES, executionLimits: { maxArrayElements: 12 } });
  const skipped = await b2.exec("grep -c zzz big.txt");
  assert.deepEqual([skipped.stdout, skipped.stderr, skipped.exitCode], ["0\n", "", 1]);
});

test("generic work and live-memory limits end with 126 and no partial stdout", async () => {
  const bWork = new Bash({ cwd: "/w", files: BASE_FILES, executionLimits: { maxWorkUnits: 25 } });
  const rWork = await bWork.exec("echo before; grep ab big.txt; echo after");
  assert.equal(rWork.exitCode, 126);
  assert.ok(rWork.stdout === "" || rWork.stdout === "before\n");
  assert.match(rWork.stderr, /work limit exceeded/);
  assert.equal((await bWork.exec("echo ok")).stdout, "ok\n");

  const bMem = new Bash({ cwd: "/w", files: { "/w/huge.txt": "a\n".repeat(30_000) }, executionLimits: { maxLiveBytes: 128_000 } });
  const rMem = await bMem.exec("echo before; grep a huge.txt; echo after");
  assert.equal(rMem.exitCode, 126);
  assert.equal(rMem.stdout, "before\n");
  assert.match(rMem.stderr, /live byte limit exceeded/);
  assert.equal((await bMem.exec("echo ok")).stdout, "ok\n");
});

test("S9 regex blow-up finishes in under 250 ms", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const input = "a".repeat(4096) + "b\n";
  const t0 = performance.now();
  const r = await bash.exec("grep -E '(a|aa)+$'", { stdin: input });
  const ms = performance.now() - t0;
  assert.ok(ms < 250, `grep took ${ms.toFixed(1)} ms`);
  assert.ok([0, 1, 126].includes(r.exitCode), `unexpected exit ${r.exitCode}`);
});
