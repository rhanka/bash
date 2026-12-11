// L6b-1 S3 parity replay (alias, unalias, expansion) + direct Group D assertions (V42-V44).
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Bash } from "../../host/index.js";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { bash as ktBash } from "../kt.mjs";

/** A test-kernel Bash recording the status and limit name of the last finished run. */
function probed(options) {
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
  return { bash: ktBash(options, hooks), last };
}

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l6b1"),
  snapshotsDir: path("../cases/l6b1"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l6b1-s3.json"),
});

test("l6b1/div-alias-print (V42/V43): listing escapes embedded quotes and multi-lookup prints every found name", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "alias q=\"echo 'a b'\"; alias q; alias e1='echo 1' e2='echo 2'; alias e1 nosuch e2; echo rc:$?",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "alias q='echo '\\''a b'\\'''\nalias e1='echo 1'\nalias e2='echo 2'\nrc:1\n");
  assert.equal(r.stderr, "alias: nosuch: not found\n");
});

test("l6b1/div-sandbox-caps-alias (V44): joined expansion over maxStringLength exits 126 with the alias name", async () => {
  const { bash, last } = probed({ executionLimitProfile: "normal", executionLimits: { maxStringLength: 48 } });
  const r = await bash.exec(
    "shopt -s expand_aliases; alias big='echo AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'; big xxxxxxxxxxxxxxxxxxxxxxxx",
  );
  assert.equal(r.exitCode, 126);
  assert.equal(last.limit, "maxStringLength");
  assert.equal(last.status, "limit-exceeded");
  assert.equal(r.stderr, "bash: big: string length limit exceeded (48 bytes)\n");
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("l6b1/div-sandbox-caps-alias (V44): joined expansion over maxSourceBytes exits 126 with the alias name", async () => {
  const { bash, last } = probed({
    executionLimitProfile: "normal",
    executionLimits: { maxSourceBytes: 48 },
    env: { BASH_ALIAS_b: "echo", v: "x".repeat(60) },
  });
  const r = await bash.exec("shopt -s expand_aliases; b $v");
  assert.equal(r.exitCode, 126);
  assert.equal(last.limit, "maxSourceBytes");
  assert.equal(last.status, "limit-exceeded");
  assert.equal(r.stderr, "bash: b: script input size limit exceeded (48 bytes)\n");
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("l6b1/div-sandbox-caps-alias (V44): alias chain through eval stops at maxSourceDepth with the alias name", async () => {
  const { bash, last } = probed({ executionLimitProfile: "normal", executionLimits: { maxSourceDepth: 4 } });
  const defs = Array.from({ length: 10 }, (_, i) => `alias a${i}='eval a${i + 1}'`).join("; ");
  const r = await bash.exec(`shopt -s expand_aliases; ${defs}; a0`);
  assert.equal(r.exitCode, 126);
  assert.equal(last.limit, "maxSourceDepth");
  assert.equal(last.status, "limit-exceeded");
  assert.equal(r.stderr, "bash: a2: maximum nesting depth (4) exceeded, increase executionLimits.maxSourceDepth\n");
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("unalias -a: first word clears all aliases and ignores later words; later -a is a name", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec("alias a='echo A' b='echo B'; unalias -a nosuch; echo rc:$?; alias; echo done");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["rc:0\ndone\n", "", 0]);
  const r2 = await bash.exec("alias a='echo A'; unalias nosuch -a; echo rc:$?; alias a");
  assert.deepEqual([r2.stdout, r2.stderr], ["rc:1\nalias a='echo A'\n", "unalias: nosuch: not found\nunalias: -a: not found\n"]);
  const r3 = await new Bash({ executionLimitProfile: "normal" }).exec("unalias -a; echo rc:$?");
  assert.equal(r3.stdout, "rc:0\n");
});
