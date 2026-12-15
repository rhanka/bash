import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "../host/index.js";

const INTERNAL = Symbol.for("@sentropic/bash.internal");
function probed(executionLimits, extra = {}, fuel = false) {
  const last = {}; let yields = 0; let mem = () => 0n;
  const bash = new Bash({
    executionLimitProfile: "normal", executionLimits, ...extra,
    [INTERNAL]: {
      onEngine(e) {
        mem = () => e.usage?.().used ?? 0n;
        const w = (orig, force) => function (...a) {
          const r = orig.apply(this, force ? [1n] : a);
          if (r.tag === "out-of-fuel") yields++;
          if (r.tag === "done") Object.assign(last, { status: r.val.status, limit: r.val.limitName });
          return r;
        };
        e.Fiber.prototype.run = w(e.Fiber.prototype.run, fuel); e.Fiber.prototype.resume = w(e.Fiber.prototype.resume, false);
      }, ...extra[INTERNAL],
    },
  });
  return { bash, last, get yields() { return yields; }, mem: () => mem() };
}

test("S5 Group D runtime limits: concat 13, loops 41b, arrays 43a, stress 73c", async () => {
  const rows = [
    [{ maxStringLength: 256 }, "awk 'BEGIN { x = \"ab\"; for (i = 0; i < 7; i++) x = x x; ORS = \"\"; print x }' | wc -c", "256\n", "awk 'BEGIN { print \"pre\"; x = \"ab\"; for (i = 0; i < 8; i++) x = x x; print \"post\" } END { print \"end\" }'; echo follow", "maxStringLength", "pre\n", "awk: awk: string concatenation size limit exceeded (256 bytes)\n"],
    [{ maxAwkIterations: 2 }, "awk 'BEGIN { for (i = 0; i < 2; i++) { for (j = 0; j < 2; j++) print i, j } }'", "0 0\n0 1\n1 0\n1 1\n", "awk 'BEGIN { print \"pre\"; for (i = 0; i < 3; i++) print i } END { print \"end\" }'; echo follow", "maxAwkIterations", "pre\n0\n1\n", "awk: awk: for loop exceeded maximum iterations (2)\n"],
    [{ maxAwkIterations: 2 }, "awk 'BEGIN { for (i = 0; i < 2; i++) print i }'", "0\n1\n", "awk 'BEGIN { print \"pre\"; i = 0; while (i < 3) { i++; continue } } END { print \"end\" }'; echo follow", "maxAwkIterations", "pre\n", "awk: awk: while loop exceeded maximum iterations (2)\n"],
    [{ maxAwkIterations: 2 }, "awk 'BEGIN { i = 0; do { i++ } while (i < 2); print i }'", "2\n", "awk 'BEGIN { print \"pre\"; i = 0; do { i++ } while (i < 3) } END { print \"end\" }'; echo follow", "maxAwkIterations", "pre\n", "awk: awk: do-while loop exceeded maximum iterations (2)\n"],
    [{ maxArrayElements: 3 }, "awk 'BEGIN { a[1] = 1; a[2] = 2; a[3] = 3; a[2] = 20; delete a[1]; a[4] = 4; print a[2], a[3], a[4] }'", "20 3 4\n", "awk 'BEGIN { print \"pre\"; a[1] = 1; a[2] = 2; a[3] = 3; a[4] = 4; print \"post\" } END { print \"end\" }'; echo follow", "maxArrayElements", "pre\n", "awk: array element limit exceeded (3)\n"],
    [{ maxArrayElements: 100 }, "awk 'BEGIN { for (i = 0; i < 100; i++) a[\"k\" i] = i; print a[\"k99\"] }'", "99\n", "awk 'BEGIN { print \"pre\"; for (i = 0; i < 101; i++) a[\"k\" i] = i } END { print \"end\" }'; echo follow", "maxArrayElements", "pre\n", "awk: array element limit exceeded (100)\n"],
  ];
  for (const [lim, okSc, okOut, failSc, wantLim, failOut, failErr] of rows) {
    const p = probed(lim); assert.equal((await p.bash.exec(okSc)).stdout, okOut);
    const before = p.mem(); const r = await p.bash.exec(failSc);
    assert.deepEqual([r.exitCode, p.last.status, p.last.limit, r.stdout, r.stderr], [126, "limit-exceeded", wantLim, failOut, failErr]);
    assert.equal((await p.bash.exec("awk 'BEGIN { a[\"ok\"] = 1; print a[\"ok\"] }'")).stdout, "1\n");
    assert.ok(p.mem() <= before + 8192n);
  }
});

test("S5 fuel-sliced loops, for-in mutation, and coverage equivalence", async () => {
  const big = Array.from({ length: 40 }, (_, i) => `${i % 5} ${i}\n`).join("");
  const hitsA = []; const hitsB = []; const prog = "awk '{ a[$1] += $2 } END { for (k in a) print k, a[k] }'";
  const full = await new Bash({ coverage: { hit: (f) => hitsA.push(f) } }).exec(prog, { stdin: big });
  const sliced = probed({}, { coverage: { hit: (f) => hitsB.push(f) } }, true);
  const res = await sliced.bash.exec(prog, { stdin: big });
  assert.ok(sliced.yields > 0); assert.deepEqual([res.stdout, res.stderr, res.exitCode, hitsB], [full.stdout, full.stderr, full.exitCode, hitsA]);
});
