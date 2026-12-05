import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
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

// The host fs API caps a path at `maxStringLength` (EFBIG), so listing the VFS of
// `l4/cap-string-and-array` (`maxStringLength: 8`) throws; that run writes no file, so its listing
// counts as empty. Every other case keeps the error.
const adapter = {
  name: sentropic.name,
  version: sentropic.version,
  async create(init) {
    const session = await sentropic.create(init);
    const lim = init.engine?.executionLimits ?? {};
    if (lim.maxStringLength !== 8 || lim.maxArrayElements !== 3) return session;
    const readFs = session.readFs.bind(session);
    session.readFs = () => readFs().catch((e) => {
      if (String(e?.message).startsWith("EFBIG")) return new Map();
      throw e;
    });
    return session;
  },
};

defineParityTests({
  adapter,
  casesDir: path("../cases/l4"),
  snapshotsDir: path("../cases/l4"),
  exclusions: path("./exclusions.json"),
  reportPath,
});

test("l4 parity report: 48 passed, V11-V14 excluded", () => {
  const report = JSON.parse(readFileSync(reportPath, "utf8"));
  assert.equal(report.cases, 52);
  assert.equal(report.passed, 48);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.deepEqual(report.excluded, {
    sandbox: 1,
    "upstream-defect": 3,
  });
});

/** Runs every step of a divergence case on a fresh `Bash` with the step's env. */
async function runDivergence(name) {
  const c = JSON.parse(readFileSync(path(`../cases/l4/${name}.case.json`), "utf8"));
  const results = [];
  for (const step of c.steps) {
    results.push(await new Bash({ executionLimitProfile: "normal", env: step.env }).exec(step.script));
  }
  return results;
}

test("l4/div-prompt-clock (V11): @P clock escapes format the virtual clock with $TZ", async () => {
  const [utc, est] = await runDivergence("div-prompt-clock");
  assert.equal(utc.stdout, "Thu Jan  1|00:00:00|12:00:00|12:00 AM|00:00|00:00:00|1970-01-01 UTC\n");
  assert.equal(est.stdout, "Wed Dec 31|19:00:00|07:00 PM|1969-12-31 19:00:00 EST -0500\n");
  for (const r of [utc, est]) {
    assert.equal(r.stderr, "");
    assert.equal(r.exitCode, 0);
  }
});

test("l4/div-case-toggle (V12): ${x~} and ${x~~} toggle case like GNU bash", async () => {
  const [r] = await runDivergence("div-case-toggle");
  assert.equal(r.stdout, "<HElLo 42 WoRlD><HeLlO 42 wOrLd><abC><HELLO 42 wORLD><><FOo><baR><FoO><bAr>\n");
  assert.equal(r.stderr, "");
  assert.equal(r.exitCode, 0);
});

test("l4/div-transform-kv (V14): @K and @k follow GNU bash on arrays and quote scalars", async () => {
  const [r] = await runDivergence("div-transform-kv");
  assert.equal(
    r.stdout,
    "<$'a\\'b'><$'a\\'b'><><>" +
      '<0 "one" 1 "two 2"><0><one><1><two 2><0:one:1:two 2>' +
      '<"k 2" "v \\"2\\"" k1 "v1"><k 2><v "2"><k1><v1><>\n',
  );
  assert.equal(r.stderr, "");
  assert.equal(r.exitCode, 0);
});

test("l4-2 follow-ups: literal declare splits, pipeline stages keep their own state, set -u in a subshell", async () => {
  const cases = [
    ["v='a b'; declare -a z=(1 $v); echo ${#z[@]} ${z[2]}", "3 b\n"],
    ["set -- x; set -- a b | cat; a[0]=1 | cat; shopt -s extglob | cat; echo $# ${#a[@]} $BASHOPTS", "1 0 globskipdots\n"],
    ["(set -u; echo $nope; echo no); echo after $?", "after 1\n"],
    [`echo ${"${a:-".repeat(199)}end${"}".repeat(199)}`, "end\n"],
    ["x='  a  b  '; y=' '; printf '<%s>' -$x- a${y}b; echo", "<-a><b><-><a><b>\n"],
  ];
  for (const [script, stdout] of cases) {
    const r = await new Bash({ executionLimitProfile: "normal" }).exec(script);
    assert.equal(r.stdout, stdout, script);
  }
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

test("l4-1 review witnesses run on the WASM kernel without trapping", async () => {
  const cases = [
    ['x="x++"; echo $((x++)); x="x+=1"; ((x+=1)); echo st:$?', "st:1\n"],
    ["a=1; c=3; c=$((a[1]=5)); a=1; b=2; c=3; b=$((a[1]=5)); echo \"b=$b c=$c\"", "b=5 c=3\n"],
    ["echo a; break; echo b; for i in 1 2; do echo $i; break 5; done; echo e", "a\nb\n1\ne\n"],
    ["exit 3 | echo hi; echo after $?", "hi\nafter 0\n"],
    ["set -- 1; f() { exit 2; }; f a b c | cat; echo \"$# $1\"; f x y | f z; echo \"$# $1\"", "1 1\n1 1\n"],
  ];
  for (const [script, stdout] of cases) {
    const r = await new Bash({ executionLimitProfile: "normal" }).exec(script);
    assert.equal(r.stdout, stdout, script);
    assert.equal(r.exitCode, 0, script);
  }
});

test("l4-2 review: @P, ${x//pat/} and stage or subshell state copies stay bounded by the work limit", async () => {
  const timed = async (script, executionLimits = {}) => {
    const t = performance.now();
    const r = await new Bash({ executionLimitProfile: "normal", executionLimits }).exec(script);
    return { ...r, ms: performance.now() - t };
  };
  // An unclosed \D{ repeated 131,072 times: one pass over the string, not one per escape.
  const prompt = await timed('x="\\\\D{"; for ((i=0;i<17;i++)); do x="$x$x"; done; y=${x@P}; echo ${#y}');
  assert.equal(prompt.stdout, "393216\n");
  assert.ok(prompt.ms < 5000, `${prompt.ms} ms`);
  const capped = await timed('x="\\\\D{"; for ((i=0;i<17;i++)); do x="$x$x"; done; y=${x@P}', { maxWorkUnits: 20000 });
  assert.equal(capped.exitCode, 126);
  assert.match(capped.stderr, /aggregate work limit exceeded \(20000\)/);
  // A pattern that never matches is one forward scan, not one scan per start position.
  const replace = await timed("x=a; for ((i=0;i<16;i++)); do x=\"$x$x\"; done; y=${x//*b/c}; echo ${#y}");
  assert.equal(replace.stdout, "65536\n");
  assert.ok(replace.ms < 5000, `${replace.ms} ms`);
  // Each pipeline stage and subshell pays for copying a 20,000-element array.
  const fill = "a=(); for ((i=0;i<20000;i++)); do a[i]=$i; done; for ((j=0;j<20;j++)); do ";
  assert.equal((await timed(`${fill}:; done; echo done`, { maxWorkUnits: 300000 })).stdout, "done\n");
  for (const body of [": | :", "( : )"]) {
    const r = await timed(`${fill}${body}; done; echo done`, { maxWorkUnits: 300000 });
    assert.equal(r.exitCode, 126, body);
    assert.match(r.stderr, /aggregate work limit exceeded \(300000\)/, body);
  }
});

test("l4-2 review: stages and subshells pay for copying the environment", async () => {
  const env = Object.fromEntries(Array.from({ length: 30000 }, (_, i) => [`v${i}`, "1"]));
  const run = (body) =>
    new Bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 300000 }, env }).exec(
      `for ((j=0;j<20;j++)); do ${body}; done; echo done`,
    );
  assert.equal((await run(":")).stdout, "done\n");
  for (const body of [": | :", "( : )"]) {
    const r = await run(body);
    assert.equal(r.exitCode, 126, body);
    assert.match(r.stderr, /aggregate work limit exceeded \(300000\)/, body);
  }
});
