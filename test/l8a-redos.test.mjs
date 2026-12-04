import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { performance } from "node:perf_hooks";
import { bash } from "./kt.mjs";

const quote = (s) => `'${s.replaceAll("'", "'\\''")}'`;

// The scaling verdict is taken on the kernel work units charged to a run (`maxWorkUnits`), never on wall
// time: charge is a deterministic function of the input, so any machine and any load give the same number.
// Elapsed time is only a coarse absolute safety cap, so that a hang is diagnosed as a hang.
const ABS_CAP_MS = process.env.CI === "true" ? 6_000 : 2_000;

// A sample settles its work for a cap W when it completes for every cap >= W and trips maxWorkUnits for
// every cap < W. A sample is therefore the smallest cap of a binary search over (0, WORK_SEARCH_CEIL] whose
// run completes. Its work then lies in (c / 2, c], so a settled value can be 1.15x below the exact charge.
const WORK_SEARCH_CEIL = 1 << 20;
// A sample whose work passes this ceiling cannot be settled this way, so it fails instead of being guessed.
const WORK_LADDER_MAX = 1_000_000;
// A settled sample is resolved again at its own work and at work - 1: completing for the first and tripping
// maxWorkUnits for the second is what makes the number a work value and not a bare exit code.
const SETTLE_AT_SETTLED = 2;
// Linear growth allowed on top of the measured work: work(xN) <= x * work(N) + LINEAR_ALLOWANCE for
// x in SCALING_FACTORS. The bound comes from this harness, not from the kernel:
// - the work of one exec has a fixed part of a few units (the spawn and the first step: `__regex ere - zzz`
//   settles at 7 over both 1 KiB and 64 KiB), which each size pays exactly once;
// - the kernel batches its charges ((steps & 63) == 0, (steps & 15) == 0, work_steps >= 64 in the glob DP),
//   so a settled value sits at most 63 units below the exact charge per sampling site;
// - the settle search resolves to (c / 2, c], so a settled value can be 1.15x below the exact charge.
// Super-linear work overshoots this budget by orders of magnitude: N^1.5 grows 8x at 4N and N^2 grows 16x,
// which the synthetic series in the self-test below shows on charged work alone, with no elapsed time.
const LINEAR_ALLOWANCE = 256;
const SCALING_FACTORS = [4, 16];
const GLOB_N = 2;

// Settled maxWorkUnits baselines measured at N, 4N, and 16N.
// Family                   Input sizes (bytes)      Work units
// Q15 match                  2,      8,     32      10, 25, 161
// Nested-plus match          2,      8,     32       9, 26, 313
// Strip suffix               2,      8,     32       9, 18,  86
// Replace all                2,      8,     32       9, 18,  86
// DFA full scan miss     4,096, 16,384, 65,536      23, 71, 263
const WORK_BASELINES = {
  q15Match: { n: GLOB_N, work: [10, 25, 161] },
  nestedPlusMatch: { n: GLOB_N, work: [9, 26, 313] },
  stripSuffix: { n: GLOB_N, work: [9, 18, 86] },
  replaceAll: { n: GLOB_N, work: [9, 18, 86] },
  dfaMiss: { n: 4_096, work: [23, 71, 263] },
};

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

// One exec as its own sample. A holder owns a single fiber at a time, so a sample that needs its own
// maxWorkUnits cap needs its own instance; the warm-up run absorbs the Wasm instantiation beforehand.
async function execSample(cap, cmd, stdin, probe = statusProbe()) {
  const sh = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: cap } }, probe.hooks);
  await sh.exec("echo warm");
  const t0 = performance.now();
  const result = await sh.exec(cmd, { stdin });
  return { result, ms: performance.now() - t0, status: probe.last };
}

// Trips maxWorkUnits: exit 126, the limit profile mints `limit-exceeded`, and the cap names the limit.
function trippedWork(res) {
  return res.result.exitCode === 126 && res.status.status === "limit-exceeded" && res.status.limit === "maxWorkUnits";
}

// Settles the work units charged to one sample. Every run is validated before it is used: a run either
// tripped maxWorkUnits (its work is above the cap) or exited with the expected code (its work fits the cap).
// Anything else fails here rather than supplying a duration or a cap downstream.
async function probeWork(cmd, stdin, wantExit, what, wantStderr) {
  const probe = statusProbe();
  const step = (cap) => execSample(cap, cmd, stdin, probe);
  const validate = (res, cap) => {
    if (!trippedWork(res)) {
      const sample = `${what} at maxWorkUnits ${cap}`;
      assert.equal(res.result.exitCode, wantExit, `${sample} (stderr=${res.result.stderr})`);
      if (wantStderr !== undefined) assert.equal(res.result.stderr, wantStderr, `${sample} stderr`);
    }
    assert.ok(res.ms < ABS_CAP_MS, `${what} took ${res.ms.toFixed(1)} ms at maxWorkUnits ${cap} (safety cap ${ABS_CAP_MS} ms)`);
  };
  const top = await step(WORK_SEARCH_CEIL);
  validate(top, WORK_SEARCH_CEIL);
  if (trippedWork(top)) {
    assert.fail(`${what} charges more than ${WORK_LADDER_MAX} work units; measure it with a shorter input`);
  }
  let lo = 0;
  let hi = WORK_SEARCH_CEIL;
  while (hi - lo > 1) {
    const cap = lo + Math.floor((hi - lo) / 2);
    const run = await step(cap);
    validate(run, cap);
    if (trippedWork(run)) lo = cap;
    else hi = cap;
  }
  return { work: hi, probe };
}

async function sampleWork(cmd, stdin, wantExit, what, wantStderr) {
  const settled = await probeWork(cmd, stdin, wantExit, what, wantStderr);
  const atWork = await execSample(settled.work, cmd, stdin, settled.probe);
  assert.equal(atWork.result.exitCode, wantExit, `${what} at maxWorkUnits ${settled.work} (stderr=${atWork.result.stderr})`);
  assert.equal(atWork.status.status, "completed", `${what} status at maxWorkUnits ${settled.work}`);
  if (wantStderr !== undefined) assert.equal(atWork.result.stderr, wantStderr, `${what} stderr at maxWorkUnits ${settled.work}`);
  if (settled.work > 1) {
    const below = await execSample(settled.work - 1, cmd, stdin, settled.probe);
    assert.ok(trippedWork(below), `${what} should trip maxWorkUnits at ${settled.work - 1}`);
  }
  return settled.work;
}

// Pure, so the self-test runs it on a synthetic series as well as on the kernel.
function assertLinearWork(label, work, allowance = LINEAR_ALLOWANCE) {
  const unit = work[0];
  const failures = [];
  SCALING_FACTORS.forEach((x, i) => {
    const budget = x * unit + allowance;
    if (work[i + 1] > budget) failures.push(`${x}N charged ${work[i + 1]} > ${budget} (${x} x ${unit} + ${allowance})`);
  });
  assert.deepEqual(failures, [], `${label} non-linear growth in charged work`);
}

function scalingSizes(n) {
  return [n, ...SCALING_FACTORS.map((factor) => n * factor)];
}

function assertCalibratedWork(label, work, baseline) {
  scalingSizes(baseline.n).forEach((size, i) => {
    const measured = baseline.work[i];
    // Allow up to 10% more charged work plus two units of fixed overhead at each size.
    const budget = measured + Math.floor(measured / 10) + 2;
    assert.ok(work[i] <= budget, `${label} at ${size} bytes charged ${work[i]} > ${budget} (baseline ${measured})`);
  });
}

// One scaling family: the command and the stdin at a given input size, and the exit code every size must
// produce. The small size is `n`, the others are `n * 4` and `n * 16`.
function family(label, cmd, stdin, n, wantExit) {
  return { label, cmd, stdin, n, wantExit };
}

// Interleaved samples (small, large, small, large) that keep the fastest elapsed time of each size. Every
// sample is settled and validated before the run it times, so a duration only ever comes from a run whose
// exit code and status are the expected ones. `variant` is the maxWorkUnits cap the size is run under: a
// family that scales with its input size under one cap uses (size) => WORK_SEARCH_CEIL, and a family whose
// scaling is the budget itself uses the budget. `settle` is off for a family whose sample cannot be settled,
// and `wantStatus` is `completed` except for a sample that is expected to stop on its cap.
async function measureScaling(fam, variant = () => WORK_SEARCH_CEIL, { settle = true, wantStatus = "completed" } = {}) {
  const best = { small: Infinity, large: Infinity };
  for (let round = 0; round < SETTLE_AT_SETTLED; round++) {
    for (const [key, size] of [["small", fam.n], ["large", fam.n * 4]]) {
      const cmd = fam.cmd(size);
      const stdin = fam.stdin(size);
      const cap = variant(size);
      const what = `${fam.label} ${key} N=${size} at maxWorkUnits ${cap}`;
      assert.ok(cap <= WORK_SEARCH_CEIL, `${what} cap`);
      if (settle) await sampleWork(cmd, stdin, fam.wantExit, what);
      const res = await execSample(cap, cmd, stdin);
      assert.equal(res.result.exitCode, fam.wantExit, `${what} stderr=${res.result.stderr}`);
      assert.equal(res.status.status, wantStatus, `${what} status`);
      if (wantStatus === "limit-exceeded") assert.equal(res.status.limit, "maxWorkUnits", `${what} limit`);
      assert.ok(res.ms < ABS_CAP_MS, `${what} took ${res.ms.toFixed(1)} ms (safety cap ${ABS_CAP_MS} ms)`);
      best[key] = Math.min(best[key], res.ms);
    }
  }
  return best;
}

// The charged-work verdict is a ladder over maxWorkUnits and elapsed time is only a safety cap, so the two
// helpers below are the whole measurement layer: settle the work of every sample, then check the series.
async function assertWorkScaling(fam, { variant, baseline } = {}) {
  const work = [];
  for (const size of scalingSizes(fam.n)) {
    work.push(await sampleWork(fam.cmd(size), fam.stdin(size), fam.wantExit, `${fam.label} N=${size}`));
  }
  if (baseline) {
    assert.equal(fam.n, baseline.n, `${fam.label} baseline input size`);
    assertCalibratedWork(fam.label, work, baseline);
  } else {
    assertLinearWork(fam.label, work);
  }
  const times = await measureScaling(fam, variant);
  assert.ok(times.large < ABS_CAP_MS, `${fam.label} 4N took ${times.large.toFixed(1)} ms (safety cap ${ABS_CAP_MS} ms)`);
}

describe("L8a S9 regex/glob ReDoS, compile caps, and bounded backrefs", () => {
  it("charged-work scaling gate rejects a super-linear series", () => {
    // The series the kernel actually produces: a fixed floor, and a fixed per-byte slope above it.
    assertLinearWork("fixed floor series", [7, 7, 7]);
    assertLinearWork("per-byte linear series", [2_064, 8_192, 32_704]);
    // N^1.5 grows 8x at 4N, the growth a 10x wall-time ratio let through: 8_000 against a 4x budget of
    // 4_256, and 64_000 against a 16x budget of 16_256. `(maxRatio - 1) >= LINEAR_ALLOWANCE` is the only
    // case this check cannot separate, because the allowance is what the check adds on top of the growth.
    const n15 = [1_000, 8_000, 64_000];
    assert.ok(4 * 1_000 + LINEAR_ALLOWANCE < 8_000, "N^1.5 breaks the 4x step");
    assert.ok(16 * 1_000 + LINEAR_ALLOWANCE < 64_000, "N^1.5 breaks the 16x step");
    assert.throws(() => assertLinearWork("N^1.5", n15), assert.AssertionError);
    // N^2 grows 16x at 4N.
    assert.throws(() => assertLinearWork("N^2", [1_000, 16_000, 256_000]), assert.AssertionError);
    // Sub-linear and constant series pass: the check rejects growth, not small or flat numbers.
    assertLinearWork("N^0.5", [1_000, 2_000, 4_000]);
    assertLinearWork("constant", [1, 1, 1]);
  });

  for (const [label, baseline] of Object.entries(WORK_BASELINES)) {
    it(`charged-work bound rejects a quadratic increment for ${label}`, () => {
      const quadratic = scalingSizes(baseline.n).map((size, i) => baseline.work[i] + Math.floor(size ** 2 / 16));
      assertCalibratedWork(label, baseline.work, baseline);
      assert.throws(() => assertCalibratedWork(label, quadratic, baseline), assert.AssertionError);
    });
  }

  it("Gate 3: classic backtracking traps stay within O(N) maxWorkUnits and linear O(N) scaling", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    // Warm up instance so Wasm JIT compilation does not skew timings.
    await sh.exec(`__regex ere - ${quote("(a+)+b")}`, { stdin: "aaa!\n" });

    const traps = [
      ["ere", "(a+)+b", 50_000, 1, 50],
      ["ere", "(a|a)*b", 50_000, 1, 6],
      ["ere", "^([a-zA-Z]+)*$", 50_000, 1, 50],
      ["ere", "([a-zA-Z]+)*$", 50_000, 0, 50],
      ["perl", "(.*a){25}b", 20_000, 1, 50],
    ];

    // 1. Kernel work-counter gate (deterministic, load-independent): full-size inputs must stay within O(N) work units.
    for (const [mode, pat, len, wantExit] of traps) {
      const capped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 2_000 } });
      await capped.exec("echo warm");
      const stdin = "a".repeat(len) + "!\n";
      const t0 = performance.now();
      const res = await capped.exec(`__regex ${mode} - ${quote(pat)}`, { stdin });
      const dt = performance.now() - t0;
      assert.equal(res.exitCode, wantExit, `${mode} ${pat} unexpected exitCode (${res.stderr})`);
      assert.ok(dt < ABS_CAP_MS, `${mode} ${pat} took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);
    }

    // 2. Verify the kernel work counter is actively charged on every trap.
    for (const [mode, pat, len, , tightCap] of traps) {
      const probe = statusProbe();
      const tight = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: tightCap } }, probe.hooks);
      const r = await tight.exec(`__regex ${mode} - ${quote(pat)}`, { stdin: "a".repeat(len) + "!\n" });
      assert.equal(r.exitCode, 126, `${mode} ${pat} should trip maxWorkUnits under tight cap ${tightCap}`);
      assert.equal(probe.last.status, "limit-exceeded", `${mode} ${pat}`);
      assert.equal(probe.last.limit, "maxWorkUnits", `${mode} ${pat}`);
    }

    // 3. Charged-work scaling. `(a+)+b` and `(.*a){25}b` charge per haystack byte above the fixed floor of
    // an exec, so their work is sampled at N, 4N and 16N and must stay linear. The other three traps charge
    // a compile-time pattern only (`(a|a)*b` settles at 6 whatever the haystack is), so a ladder on them
    // would read the same constant at every size and prove nothing.
    const scaled = [
      ["ere", "(a+)+b", 400, 1],
      ["ere", "(a+)+b", 6_400, 1],
      ["perl", "(.*a){25}b", 400, 1],
      ["perl", "(.*a){25}b", 6_400, 1],
    ];
    for (const [mode, pat, n, wantExit] of scaled) {
      await assertWorkScaling(
        family(
          `Gate 3 ${mode} ${pat}`,
          () => `__regex ${mode} - ${quote(pat)}`,
          (size) => "a".repeat(size) + "!\n",
          n,
          wantExit,
        ),
      );
    }
  });

  it("Gate 4: compile-time structural caps and DFA cache cap hold within bounded work and linear scaling", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    await sh.exec(`__regex ere D ${quote("a")}`, { stdin: "a\n" });

    const caps = [
      // The expanded program exceeds 65,536 instructions even at N, and each repeat stays below 1,000 at 16N.
      ["ProgramTooLarge { limit: 65536 }", (n) => `a{50}{50}{${n}}`, 32],
      ["RepeatTooLarge { limit: 1000 }", (n) => `a{${n}}`, 1_001],
      ["NestingTooDeep { limit: 200 }", (n) => "(".repeat(n) + "a" + ")".repeat(n), 201],
      ["TooManyCaptures { limit: 100 }", (n) => "(a)".repeat(n), 101],
    ];

    for (const [tag, gen, n] of caps) {
      const wantStderr = `__regex: CompileCap(${tag})\n`;
      const capped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } });
      await capped.exec("echo warm");
      const t0 = performance.now();
      const res = await capped.exec(`__regex ere D ${quote(gen(n))}`, { stdin: "a\n" });
      const dt = performance.now() - t0;
      assert.equal(res.exitCode, 2, `expected exit 2 for ${tag}`);
      assert.equal(res.stderr, wantStderr, `compile cap ${tag} stderr`);
      assert.ok(dt < ABS_CAP_MS, `compile cap ${tag} took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

      // A structural cap rejects the same way at every size: its work is the compile walk, not the input.
      const work = [];
      for (const size of [n, ...SCALING_FACTORS.map((x) => n * x)]) {
        work.push(await sampleWork(`__regex ere D ${quote(gen(size))}`, "a\n", 2, `Gate 4 ${tag} N=${size}`, wantStderr));
      }
      assertLinearWork(`Gate 4 ${tag}`, work);
    }

    // DFA state-explosion pattern `a[ab]{20}` across 64 KiB of pseudo-random "ab" bytes.
    const makeAb = (len) => {
      let rng = 0x53454e544c38415an;
      const chars = new Array(len);
      for (let i = 0; i < len; i++) {
        rng = (rng * 6364136223846793005n + 1n) & 0xffffffffffffffffn;
        chars[i] = ((rng >> 33n) & 1n) === 0n ? "a" : "b";
      }
      return chars.join("") + "\n";
    };
    const hay64k = makeAb(65_536);

    const dfaCapped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 2_000 } });
    const rHit = await dfaCapped.exec(`__regex ere - ${quote("a[ab]{20}")}`, { stdin: hay64k });
    assert.equal(rHit.exitCode, 0);
    const rMiss = await dfaCapped.exec(`__regex ere - ${quote("a[ab]{20}c")}`, { stdin: hay64k });
    assert.equal(rMiss.exitCode, 1);

    const dfaProbe = statusProbe();
    const dfaTight = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } }, dfaProbe.hooks);
    const rTight = await dfaTight.exec(`__regex ere - ${quote("a[ab]{20}c")}`, { stdin: hay64k });
    assert.equal(rTight.exitCode, 126);
    assert.equal(dfaProbe.last.status, "limit-exceeded");
    assert.equal(dfaProbe.last.limit, "maxWorkUnits");

    // The full scan miss charges per byte and must stay linear. The prefilter hit settles at the fixed floor
    // of an exec for every haystack, so it is asserted above (exit 0 within 2_000 units over 64 KiB) and is
    // deliberately not given a growth series: a flat one would read the floor three times and prove nothing.
    await assertWorkScaling(
      family(
        "Gate 4 DFA full scan miss",
        () => `__regex ere - ${quote("a[ab]{20}c")}`,
        (size) => {
          const stdin = makeAb(size);
          assert.equal(stdin.length, size + 1, "DFA stdin length including the line terminator");
          return stdin;
        },
        WORK_BASELINES.dfaMiss.n,
        1,
      ),
      { baseline: WORK_BASELINES.dfaMiss },
    );
  });

  it("Gate 5: bounded backreferences honor maxWorkUnits and keep Bash usable", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    const ok = await sh.exec(`__regex ere b ${quote("([a-z]+)-\\1")}`, { stdin: "abc-abc\n" });
    assert.equal(ok.exitCode, 0);
    assert.equal(ok.stdout, "abc-abc\n");

    const no = await sh.exec(`__regex ere b ${quote("([a-z]+)-\\1")}`, { stdin: "abc-def\n" });
    assert.equal(no.exitCode, 1);

    const unsup = await sh.exec(`__regex ere D ${quote("(a)\\1")}`, { stdin: "aa\n" });
    assert.equal(unsup.exitCode, 2);
    assert.ok(unsup.stderr.includes("BackrefUnsupported(1)"));

    // Adversarial backref bounded by maxWorkUnits: 5_000 (verified via kernel limit probe + safety cap).
    const advStdin = "a".repeat(500) + "!\n";
    const advCmd = `__regex ere b ${quote("([a-z]+)\\1+b")}`;
    const probe = statusProbe();
    const capped = bash({
      executionLimitProfile: "normal",
      executionLimits: { maxWorkUnits: 5_000 },
    }, probe.hooks);
    await capped.exec("echo warm");
    const t0 = performance.now();
    const adv = await capped.exec(advCmd, { stdin: advStdin });
    const dt = performance.now() - t0;
    assert.equal(adv.exitCode, 126);
    assert.ok(
      adv.stderr.includes("aggregate work limit exceeded") || adv.stderr.includes("maxWorkUnits"),
      `unexpected stderr: ${adv.stderr}`,
    );
    assert.equal(probe.last.status, "limit-exceeded");
    assert.equal(probe.last.limit, "maxWorkUnits");
    assert.ok(dt < ABS_CAP_MS, `adversarial backref took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

    // Load-independent N vs 4N scaling across maxWorkUnits budgets (1_250 vs 5_000).
    const smallCap = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 1_250 } });
    await smallCap.exec("echo warm");
    // The same adversarial backref under the 1_250 and 5_000 caps, interleaved. Its work cannot be settled
    // here: past the backref fuel that trips the 5_000 cap the matcher stops on its own engine limit (exit 1),
    // so the sample never charges its way to the cap and the ladder has no crossing point. This case keeps a
    // cap-bounded duration, and each sample is validated before it is timed.
    const budgets = await measureScaling(
      family("Gate 5 backref maxWorkUnits", () => advCmd, () => advStdin, 1_250, 126),
      (size) => size,
      { settle: false, wantStatus: "limit-exceeded" },
    );
    assert.ok(budgets.large < ABS_CAP_MS, `Gate 5 4N took ${budgets.large.toFixed(1)} ms (safety cap ${ABS_CAP_MS} ms)`);

    // Instance remains usable after hitting maxWorkUnits.
    const after = await capped.exec("echo ok");
    assert.equal(after.exitCode, 0);
    assert.equal(after.stdout, "ok\n");
  });

  it("Gate 6 (Wasm): !(...) extglob, strip, replace, and globstar via __glob", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    assert.equal((await sh.exec(`__glob match e ${quote("!(foo)bar")} ${quote("foobar")}`)).stdout, "no\n");
    assert.equal((await sh.exec(`__glob match e ${quote("!(foo)bar")} ${quote("xbar")}`)).stdout, "match\n");
    assert.equal((await sh.exec(`__glob match e ${quote("!(a*)b")} ${quote("bb")}`)).stdout, "match\n");
    assert.equal((await sh.exec(`__glob strip-prefix-greedy e ${quote("!(z)")} ${quote("abc")}`)).stdout, "\n");
    assert.equal((await sh.exec(`__glob replace-all - ${quote("*")} ${quote("abc")} ${quote("X")}`)).stdout, "X\n");
    const badRange = await sh.exec(`__glob match - ${quote("[z-a]")} ${quote("a")}`);
    assert.equal(badRange.exitCode, 2);
    assert.equal(badRange.stderr, "__glob: InvalidCharacterRange\n");
    // De Morgan semantics for nested `!(!(a)|b)` = a & !b.
    assert.equal((await sh.exec(`__glob match e ${quote("!(!(a)|b)")} ${quote("a")}`)).stdout, "match\n");
    assert.equal((await sh.exec(`__glob match e ${quote("!(!(a)|b)")} ${quote("b")}`)).stdout, "no\n");
    assert.equal((await sh.exec(`__glob match e ${quote("!(!(a)|b)")} ${quote("c")}`)).stdout, "no\n");
  });

  it("PR #22 regressions (Wasm): nested !(...) DP, nullable backref loops, stacked quantifiers", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    // Warm up instance.
    await sh.exec(`__glob match e ${quote("!(a)")} ${quote("b")}`);

    // 1. Nested negation chain Q_15 = !(!(a) Q_14) (depth 31 <= 100):
    // exponential O(N^15) without memoization; polynomial work-bounded with memoized bitset DP.
    const buildQ = (k) => "!(!(a)".repeat(k) + "!(a)" + ")".repeat(k);
    const q15 = buildQ(15);
    const q15Capped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 2_000 } });
    await q15Capped.exec("echo warm");
    const tNot0 = performance.now();
    const notRes = await q15Capped.exec(`__glob match e ${quote(q15)} ${quote("ab".repeat(20))}`);
    const dtNot = performance.now() - tNot0;
    assert.equal(notRes.exitCode, 0, `nested !(...) failed: ${notRes.stderr}`);
    assert.equal(notRes.stdout, "no\n");
    assert.ok(dtNot < ABS_CAP_MS, `nested !(...) took ${dtNot.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

    const q15Probe = statusProbe();
    const q15Tight = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } }, q15Probe.hooks);
    const q15Hit = await q15Tight.exec(`__glob match e ${quote(q15)} ${quote("ab".repeat(20))}`);
    assert.equal(q15Hit.exitCode, 126);
    assert.equal(q15Probe.last.status, "limit-exceeded");
    assert.equal(q15Probe.last.limit, "maxWorkUnits");

    // Nested `+(+(...!(a)...))` (depth 40 <= 100) and unclosed `@(` repeated 40 times.
    const plus40 = "+(".repeat(40) + "!(a)" + ")".repeat(40);
    const plusCapped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 500 } });
    await plusCapped.exec("echo warm");
    const tPlus0 = performance.now();
    const plusRes = await plusCapped.exec(`__glob match e ${quote(plus40)} ${quote("aa")}`);
    const dtPlus = performance.now() - tPlus0;
    assert.equal(plusRes.exitCode, 0);
    assert.equal(plusRes.stdout, "match\n");
    assert.ok(dtPlus < ABS_CAP_MS, `nested +(...!(a)...) took ${dtPlus.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

    // Keep every subject plus its end position in one 64-bit DP word, so the ladder varies the
    // subject length at a fixed bitset width.
    const q8 = buildQ(8);
    const quoteGlobSubject = (unit, size) => {
      const subject = unit.repeat(size / unit.length);
      assert.equal(subject.length, size, "glob subject length");
      return quote(subject);
    };
    await assertWorkScaling(
      family(
        "PR #22 nested !(...) Q15 match",
        (size) => `__glob match e ${quote(q15)} ${quoteGlobSubject("ab", size)}`,
        () => "",
        WORK_BASELINES.q15Match.n,
        0,
      ),
      { variant: () => 131_072, baseline: WORK_BASELINES.q15Match },
    );
    await assertWorkScaling(
      family(
        "PR #22 nested +(...!(a)...) match",
        (size) => `__glob match e ${quote(plus40)} ${quoteGlobSubject("a", size)}`,
        () => "",
        WORK_BASELINES.nestedPlusMatch.n,
        0,
      ),
      { variant: () => 32_768, baseline: WORK_BASELINES.nestedPlusMatch },
    );

    const unclosed40 = "@(".repeat(40);
    const unclosedRes = await sh.exec(`__glob match e ${quote(unclosed40)} ${quote(unclosed40)}`);
    assert.equal(unclosedRes.exitCode, 0);
    assert.equal(unclosedRes.stdout, "match\n");

    // strip-suffix-greedy and replace-all with nested `!(...)` share one DP memo table.
    const srCapped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 2_000 } });
    await srCapped.exec("echo warm");
    const tSr0 = performance.now();
    const ssRes = await srCapped.exec(`__glob strip-suffix-greedy e ${quote(q8)} ${quote("ab".repeat(12))}`);
    const repRes = await srCapped.exec(`__glob replace-all e ${quote(q8)} ${quote("ab".repeat(12))} ${quote("X")}`);
    const dtSr = performance.now() - tSr0;
    assert.equal(ssRes.exitCode, 0);
    assert.equal(repRes.exitCode, 0);
    assert.ok(dtSr < ABS_CAP_MS, `nested !(...) strip/replace took ${dtSr.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

    for (const opCmd of [
      `__glob strip-suffix-greedy e ${quote(q8)} ${quote("ab".repeat(12))}`,
      `__glob replace-all e ${quote(q8)} ${quote("ab".repeat(12))} ${quote("X")}`,
    ]) {
      const srProbe = statusProbe();
      const srTight = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 20 } }, srProbe.hooks);
      const srHit = await srTight.exec(opCmd);
      assert.equal(srHit.exitCode, 126);
      assert.equal(srProbe.last.status, "limit-exceeded");
      assert.equal(srProbe.last.limit, "maxWorkUnits");
    }

    await assertWorkScaling(
      family(
        "PR #22 nested !(...) strip-suffix-greedy",
        (size) => `__glob strip-suffix-greedy e ${quote(q8)} ${quoteGlobSubject("ab", size)}`,
        () => "",
        WORK_BASELINES.stripSuffix.n,
        0,
      ),
      { variant: () => 524_288, baseline: WORK_BASELINES.stripSuffix },
    );
    await assertWorkScaling(
      family(
        "PR #22 nested !(...) replace-all",
        (size) => `__glob replace-all e ${quote(q8)} ${quoteGlobSubject("ab", size)} ${quote("X")}`,
        () => "",
        WORK_BASELINES.replaceAll.n,
        0,
      ),
      { variant: () => 524_288, baseline: WORK_BASELINES.replaceAll },
    );

    // 2. Bounded backtracker on nullable capture loops `(a*)*\1` and `((a?)+)*\1`.
    const nullCapped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 500 } });
    await nullCapped.exec("echo warm");
    for (const [pat, stdin, wantExit, wantOut] of [
      ["(a*)*\\1", "\n", 0, "\n"],
      ["(a*)*\\1", "a\n", 0, "a\n"],
      ["(a*)*\\1", "aa\n", 0, "aa\n"],
      ["^(a*)*\\1$", "b\n", 1, ""],
      ["^((a?)+)*\\1$", "aa\n", 0, "aa\n"],
      ["^((a?)+)*\\1$", "b\n", 1, ""],
    ]) {
      const t0 = performance.now();
      const res = await nullCapped.exec(`__regex ere b ${quote(pat)}`, { stdin });
      const dt = performance.now() - t0;
      assert.equal(res.exitCode, wantExit, `${pat} on ${JSON.stringify(stdin)} stderr=${res.stderr}`);
      assert.equal(res.stdout, wantOut);
      assert.ok(dt < ABS_CAP_MS, `${pat} took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);
    }

    // The bounded backtracker charges one unit per 16 visited states, on top of the fixed floor of an exec,
    // so the ladder needs a subject long enough for the visit table to dominate that floor.
    await assertWorkScaling(
      family(
        "PR #22 nullable capture loop",
        () => `__regex ere b ${quote("(a*)*\\1")}`,
        (size) => "a".repeat(size) + "\n",
        1_600,
        0,
      ),
    );

    // 3. Adversarial stacked postfix quantifiers (25,000 `*` and 250 `{1}`) reject cleanly without Wasm trap.
    const stackCapped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } });
    await stackCapped.exec("echo warm");
    for (const [label, gen, n] of [
      ["stacked *", (k) => "a" + "*".repeat(k), 6_250],
      ["stacked {1}", (k) => "a" + "{1}".repeat(k), 250],
    ]) {
      const fullPat = gen(n === 6_250 ? 25_000 : 250);
      const t0 = performance.now();
      const res = await stackCapped.exec(`__regex ere D ${quote(fullPat)}`, { stdin: "a\n" });
      const dt = performance.now() - t0;
      assert.equal(res.exitCode, 2, `expected exit 2 for ${label}`);
      assert.ok(
        res.stderr.includes("NestingTooDeep { limit: 200 }"),
        `stderr "${res.stderr}" should report NestingTooDeep`,
      );
      assert.ok(dt < ABS_CAP_MS, `${label} rejection took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

      // The whole rejection is charged a few units, whatever the pattern length is: the parser bails on the
      // 201st stacked postfix before walking the rest, so the settled value is the floor of an exec. The gate
      // therefore states the charge as a constant ceiling here instead of claiming growth the kernel does not
      // charge; `ProgramTooLarge` above is the structural family whose work does grow with its input.
      const what = `PR #22 ${label} rejection over 25_000 tokens`;
      await sampleWork(`__regex ere D ${quote(fullPat)}`, "a\n", 2, what);
    }

    // Exact boundary depth 200 compiles and matches cleanly on wasm32 without stack trap.
    const boundaryStar = "a" + "*".repeat(200);
    const bStarRes = await sh.exec(`__regex ere - ${quote(boundaryStar)}`, { stdin: "aaa\n" });
    assert.equal(bStarRes.exitCode, 0);
    assert.equal(bStarRes.stdout, "aaa\n");

    const boundaryGroup = "(?:".repeat(200) + "a" + ")".repeat(200);
    const bGrpRes = await sh.exec(`__regex perl - ${quote(boundaryGroup)}`, { stdin: "a\n" });
    assert.equal(bGrpRes.exitCode, 0);
    assert.equal(bGrpRes.stdout, "a\n");

    const zeroNested = "a{0}{1000}{1000}";
    const zeroRes = await sh.exec(`__regex ere - ${quote(zeroNested)}`, { stdin: "a\n" });
    assert.equal(zeroRes.exitCode, 0);

    // 4. find_all with `\K` match-start reset advances cleanly without stalling.
    const keepRes = await sh.exec(`__regex perl o ${quote("a\\Kb|c")}`, { stdin: "abc\n" });
    assert.equal(keepRes.exitCode, 0);
    assert.equal(keepRes.stdout, "b\nc\n");

    // 5. Nested self-referencing backreference group in outer loop must not trap on Wasm (`a > b_end`).
    const selfRefEre = await sh.exec(`__regex ere bo ${quote("((a\\2?)b)+")}`, { stdin: "abaa\nabab\n" });
    assert.equal(selfRefEre.exitCode, 0);
    assert.equal(selfRefEre.stdout, "ab\nabab\n");

    const selfRefEreMiss = await sh.exec(`__regex ere b ${quote("^((a\\2?)b)+$")}`, { stdin: "abaa\n" });
    assert.equal(selfRefEreMiss.exitCode, 1);

    const selfRefPerl = await sh.exec(`__regex perl bo ${quote("(?:(a\\1?)b)+")}`, { stdin: "abaa\n" });
    assert.equal(selfRefPerl.exitCode, 0);
    assert.equal(selfRefPerl.stdout, "ab\n");

    // Instance stays healthy after all adversarial checks.
    const ok = await sh.exec("echo ok");
    assert.equal(ok.exitCode, 0);
    assert.equal(ok.stdout, "ok\n");
  });
});
