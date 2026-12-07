// L5-7 end-to-end tests: trap coverage (Gate 3), caps & cancellation (Gate 4), and security S2/S4/S10 (Gate 6).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { INTERNAL } from "../host/core/instance.js";
import { bash as ktBash } from "./kt.mjs";

function probed(executionLimits = {}, files = {}) {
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
  return { bash: ktBash({ files, executionLimitProfile: "normal", executionLimits }, hooks), last };
}

test("L5-7 gate 3: bash:builtin:trap and trap-body bash:cmd:* coverage emit when on and stay silent when off", async () => {
  const hits = [];
  const bash = new Bash({ coverage: { hit: (f) => hits.push(f) } });
  const r = await bash.exec("trap 'if true; then echo bye; fi' EXIT; trap 'echo err' ERR; false; trap -p EXIT");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["err\ntrap -- 'if true; then echo bye; fi' EXIT\nbye\n", "", 0]);
  assert.equal(hits.filter((h) => h === "bash:builtin:trap").length, 3);
  assert.ok(hits.includes("bash:cmd:If"));
  const quiet = await new Bash().exec("trap 'echo ok' EXIT");
  assert.deepEqual([quiet.stdout, quiet.exitCode], ["ok\n", 0]);
});

test("L5-7 gate 4: ERR no re-entry, recursive trap maxSourceDepth (V30), and EXIT never runs on Limit/Abort/Deadline", async () => {
  const rNoRe = await new Bash({ executionLimitProfile: "normal" }).exec("trap 'echo err:$?; false' ERR; false; echo done");
  assert.deepEqual([rNoRe.stdout, rNoRe.stderr, rNoRe.exitCode], ["err:1\ndone\n", "", 0]);

  const depthCases = [
    ["EXIT eval chain", "s='eval \"$s\"'; trap 'eval \"$s\"' EXIT; exit 0", { maxSourceDepth: 6 }, {}],
    ["ERR source chain", "trap '. /r.sh' ERR; false", { maxSourceDepth: 5 }, { "/r.sh": ". /r.sh\n" }],
    ["subshell EXIT at cap", "eval 'eval \"( trap \\\"echo sub\\\" EXIT; exit 0 )\"'", { maxSourceDepth: 2 }, {}],
  ];
  for (const [label, script, limits, files] of depthCases) {
    const { bash, last } = probed(limits, files);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, `${label}: ${r.stderr}`);
    assert.equal(last.status, "limit-exceeded", label);
    assert.equal(last.limit, "maxSourceDepth", label);
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n", `reuse after ${label}`);
  }

  for (const [label, script, limits, limitName] of [
    ["maxLoopIterations", "trap 'echo LEAK' EXIT; while :; do :; done", { maxLoopIterations: 20 }, "maxLoopIterations"],
    ["maxCommandCount", "trap 'echo LEAK' EXIT; for ((i=0;i<50;i++)); do :; done", { maxCommandCount: 10 }, "maxCommandCount"],
  ]) {
    const { bash, last } = probed(limits);
    const r = await bash.exec(script);
    assert.equal(r.exitCode, 126, label);
    assert.equal(last.status, "limit-exceeded", label);
    assert.equal(last.limit, limitName, label);
    assert.equal(r.stdout, "", `EXIT must not run on ${label}`);
    assert.equal((await bash.exec("echo alive")).stdout, "alive\n");
  }

  const ac = new AbortController();
  setTimeout(() => ac.abort(), 25);
  const abBash = new Bash({ executionLimitProfile: "normal" });
  const rAb = await abBash.exec("trap 'echo LEAK' EXIT; while :; do :; done", { signal: ac.signal });
  assert.deepEqual([rAb.exitCode, rAb.stdout], [124, ""]);
  assert.equal((await abBash.exec("echo alive")).stdout, "alive\n");

  const dlBash = new Bash({ executionLimitProfile: "normal" });
  const rDl = await dlBash.exec("trap 'echo LEAK' EXIT; while :; do :; done", { timeoutMs: 25 });
  assert.deepEqual([rDl.exitCode, rDl.stdout], [124, ""]);
  assert.equal((await dlBash.exec("echo alive")).stdout, "alive\n");
});

test("L5-7 gate 6 (S2/S4/S10): zero host calls, prototype-safe trap names, and micro maxLiveBytes cap", async () => {
  const hostCalls = [];
  const bash = new Bash({
    [INTERNAL]: {
      onEngine({ Fiber }) {
        const orig = Fiber.prototype.run;
        Fiber.prototype.run = function (...args) {
          const step = orig.apply(this, args);
          if (step.tag === "host-call") hostCalls.push(step.val.req.tag);
          return step;
        };
      },
    },
  });
  const r = await bash.exec(
    "trap 'echo bye:$?' EXIT; trap 'echo err:$?' ERR; trap 'echo h' HUP; trap -p; trap -l >/dev/null; " +
      "( trap -p EXIT; false ); f(){ false; echo ok; }; f; exit 0",
  );
  assert.equal(r.exitCode, 0);
  assert.deepEqual(hostCalls, []);

  const proto = await new Bash().exec(
    "__proto__(){ echo p; }; constructor=1; trap 'toString=2; __proto__' EXIT; exit 0",
  );
  assert.deepEqual([proto.stdout, proto.stderr, proto.exitCode], ["p\n", "", 0]);
  assert.equal(Object.getPrototypeOf(proto.env), null);
  assert.equal(proto.env.toString, "2");

  const micro = new Bash({
    executionLimitProfile: "micro",
    executionLimits: { maxLiveBytes: 32_768, maxWorkUnits: 1e9, maxLoopIterations: 1e9, maxCommandCount: 1e9 },
  });
  const rMic = await micro.exec("s=$(printf '%04096d' 0); for i in 1 2 3 4 5 6 7 8 9 10; do trap \":$s$i\" $i; done");
  assert.equal(rMic.exitCode, 126, rMic.stderr);
  assert.match(rMic.stderr, /live byte limit exceeded/);
  assert.equal((await micro.exec("echo ok")).stdout, "ok\n");
});

test("L5-7: end-to-end subshell, substitution, fd redirection, and POSIX prefix persistence with trap", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "trap 'echo par_bye:$?' EXIT; old=$(trap -p EXIT); echo \"old:$old\"; " +
      "cap=$(trap 'echo sub_bye' EXIT; echo hi); echo \"cap:$cap\"; " +
      "set -o posix; px=42 trap -p EXIT >/dev/null; echo \"px:$px\"; exit 0",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "old:trap -- 'echo par_bye:$?' EXIT\ncap:hi\nsub_bye\npx:42\npar_bye:0\n");
});
