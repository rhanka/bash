import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { bash as ktBash } from "../kt.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const reportPath = path("../../tmp/parity-report-l4.json");

function statusProbe() {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume", "cancel"]) {
        const original = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const result = original.apply(this, args);
          const value = name === "cancel" ? result : result.tag === "done" ? result.val : undefined;
          if (value) Object.assign(last, { status: value.status, limit: value.limitName });
          return result;
        };
      }
    },
  };
  return { last, hooks };
}

defineParityTests({
  adapter,
  casesDir: path("../cases/l4"),
  snapshotsDir: path("../cases/l4"),
  exclusions: path("./exclusions.json"),
  reportPath,
});

test("l4-1 parity report matches Group A (14 passed, V13 excluded, L4-2/L4-3 pending)", () => {
  const report = JSON.parse(readFileSync(reportPath, "utf8"));
  assert.equal(report.cases, 52);
  assert.equal(report.passed, 14);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.deepEqual(report.excluded, {
    "pending-l4-2": 21,
    "pending-l4-3": 16,
    "upstream-defect": 1,
  });
});

test("l4/div-arith-divmod-assign-zero (V13): /= 0 and %= 0 raise division by 0 without mutating x", async () => {
  const c = JSON.parse(readFileSync(path("../cases/l4/div-arith-divmod-assign-zero.case.json"), "utf8"));
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(c.steps[0].script);
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "c1:1:12\nc2:1:12\ne1:1:12\ne2:1:12\n");
  assert.equal(
    r.stderr,
    "bash: arithmetic expression: division by 0\nbash: arithmetic expression: division by 0\nbash: division by 0\nbash: division by 0\n",
  );
  assert.equal(r.env.x, "12");
});

test("l4-1 caps & stack safety: maxBraceExpansionResults, maxLoopIterations, deep parens, indirection depth", async () => {
  const probe = statusProbe();
  const bash = ktBash(
    {
      executionLimitProfile: "normal",
      executionLimits: { maxBraceExpansionResults: 5, maxLoopIterations: 10 },
    },
    probe.hooks,
  );
  const braceCap = await bash.exec("echo {1..20}");
  assert.equal(braceCap.exitCode, 126);
  assert.equal(probe.last.status, "limit-exceeded");
  assert.equal(probe.last.limit, "maxBraceExpansionResults");
  assert.match(braceCap.stderr, /brace_operations work limit exceeded \(5\)/);

  const alive1 = await bash.exec("echo alive");
  assert.equal(alive1.exitCode, 0);
  assert.equal(alive1.stdout, "alive\n");

  const loopCap = await bash.exec("for ((;;)); do :; done");
  assert.equal(loopCap.exitCode, 126);
  assert.equal(probe.last.status, "limit-exceeded");
  assert.equal(probe.last.limit, "maxLoopIterations");

  const alive2 = await bash.exec("echo alive");
  assert.equal(alive2.exitCode, 0);
  assert.equal(alive2.stdout, "alive\n");

  // 150-deep nested parentheses evaluate cleanly via explicit heap stack (0 Wasm traps).
  const deep = "(".repeat(150) + "42" + ")".repeat(150);
  const deepRes = await bash.exec(`echo $(( ${deep} ))`);
  assert.equal(deepRes.exitCode, 0);
  assert.equal(deepRes.stdout, "42\n");

  // 101-deep arithmetic variable indirection chain errors cleanly.
  const chain = Array.from({ length: 101 }, (_, i) => `v${i}=v${i + 1}`).join("; ") + "; v101=7; echo $((v0))";
  const indirRes = await bash.exec(chain);
  assert.equal(indirRes.exitCode, 1);
  assert.equal(indirRes.stderr, "bash: maximum variable indirection depth exceeded\n");
});
