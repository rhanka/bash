import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { performance } from "node:perf_hooks";
import { bash } from "./kt.mjs";

const quote = (s) => `'${s.replaceAll("'", "'\\''")}'`;

// Generous wall-clock safety net consistent with test/l3-caps.test.mjs and test/timing.mjs ciFactor = 3.
const CI_FACTOR = 3;
const ABS_CAP_MS = process.env.CI === "true" ? 2_000 * CI_FACTOR : 2_000;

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

// Min of 3 runs filters transient OS scheduling/GC pauses while still verifying every run.
async function measureMinMs(fn, runs = 3) {
  let best = Infinity;
  let last;
  for (let i = 0; i < runs; i++) {
    const t0 = performance.now();
    last = await fn();
    const ms = performance.now() - t0;
    if (ms < best) best = ms;
  }
  return { result: last, ms: best };
}

async function assertLinearScaling(label, smallFn, largeFn, n, { wantSmallExit, wantLargeExit, maxRatio = 10 }) {
  const small = await measureMinMs(smallFn);
  const large = await measureMinMs(largeFn);
  assert.equal(small.result.exitCode, wantSmallExit, `${label} N=${n} stderr=${small.result.stderr}`);
  assert.equal(large.result.exitCode, wantLargeExit, `${label} 4N=${n * 4} stderr=${large.result.stderr}`);
  assert.ok(large.ms < ABS_CAP_MS, `${label} 4N took ${large.ms.toFixed(1)} ms (safety cap ${ABS_CAP_MS} ms)`);
  const ratio = large.ms / Math.max(small.ms, 1);
  assert.ok(
    ratio < maxRatio,
    `${label} non-linear scaling: N=${n} took ${small.ms.toFixed(1)}ms, 4N=${n * 4} took ${large.ms.toFixed(1)}ms (ratio ${ratio.toFixed(2)}x, expected < ${maxRatio}x)`,
  );
}

describe("L8a S9 regex/glob ReDoS, compile caps, and bounded backrefs", () => {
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

    // 3. Load-independent N vs 4N time scaling check across all 5 traps (linear ~4x, exponential blows up).
    for (const [mode, pat, fullLen, wantExit] of traps) {
      const n = fullLen / 4;
      const smallIn = "a".repeat(n) + "!\n";
      const largeIn = "a".repeat(n * 4) + "!\n";
      await assertLinearScaling(
        `Gate 3 ${mode} ${pat}`,
        () => sh.exec(`__regex ${mode} - ${quote(pat)}`, { stdin: smallIn }),
        () => sh.exec(`__regex ${mode} - ${quote(pat)}`, { stdin: largeIn }),
        n,
        { wantSmallExit: wantExit, wantLargeExit: wantExit },
      );
    }
  });

  it("Gate 4: compile-time structural caps and DFA cache cap hold within bounded work and linear scaling", async () => {
    const sh = bash({ executionLimitProfile: "normal" });
    await sh.exec(`__regex ere D ${quote("a")}`, { stdin: "a\n" });

    const caps = [
      ["ProgramTooLarge { limit: 65536 }", (n) => `a{500}{${n}}`, 200],
      ["RepeatTooLarge { limit: 1000 }", (n) => `a{${n}}`, 1_001],
      ["NestingTooDeep { limit: 200 }", (n) => "(".repeat(n) + "a" + ")".repeat(n), 201],
      ["TooManyCaptures { limit: 100 }", (n) => "(a)".repeat(n), 101],
    ];

    for (const [tag, gen, n] of caps) {
      const capped = bash({ executionLimitProfile: "normal", executionLimits: { maxWorkUnits: 50 } });
      await capped.exec("echo warm");
      const t0 = performance.now();
      const res = await capped.exec(`__regex ere D ${quote(gen(n))}`, { stdin: "a\n" });
      const dt = performance.now() - t0;
      assert.equal(res.exitCode, 2, `expected exit 2 for ${tag}`);
      assert.ok(res.stderr.includes(tag), `stderr "${res.stderr}" should include "${tag}"`);
      assert.ok(dt < ABS_CAP_MS, `compile cap ${tag} took ${dt.toFixed(2)} ms (safety cap ${ABS_CAP_MS} ms)`);

      await assertLinearScaling(
        `Gate 4 ${tag}`,
        () => sh.exec(`__regex ere D ${quote(gen(n))}`, { stdin: "a\n" }),
        () => sh.exec(`__regex ere D ${quote(gen(n * 4))}`, { stdin: "a\n" }),
        n,
        { wantSmallExit: 2, wantLargeExit: 2 },
      );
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
    const hay16k = makeAb(16_384);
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

    await assertLinearScaling(
      "Gate 4 DFA a[ab]{20}c",
      () => sh.exec(`__regex ere - ${quote("a[ab]{20}c")}`, { stdin: hay16k }),
      () => sh.exec(`__regex ere - ${quote("a[ab]{20}c")}`, { stdin: hay64k }),
      16_384,
      { wantSmallExit: 1, wantLargeExit: 1 },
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
    await assertLinearScaling(
      "Gate 5 backref maxWorkUnits",
      () => smallCap.exec(advCmd, { stdin: advStdin }),
      () => capped.exec(advCmd, { stdin: advStdin }),
      1_250,
      { wantSmallExit: 126, wantLargeExit: 126 },
    );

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

    await assertLinearScaling(
      "PR #22 nested !(...) Q15",
      () => sh.exec(`__glob match e ${quote(q15)} ${quote("ab".repeat(5))}`),
      () => sh.exec(`__glob match e ${quote(q15)} ${quote("ab".repeat(20))}`),
      5,
      { wantSmallExit: 0, wantLargeExit: 0 },
    );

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

    await assertLinearScaling(
      "PR #22 nested +(...!(a)...)",
      () => sh.exec(`__glob match e ${quote(plus40)} ${quote("a".repeat(10))}`),
      () => sh.exec(`__glob match e ${quote(plus40)} ${quote("a".repeat(40))}`),
      10,
      { wantSmallExit: 0, wantLargeExit: 0 },
    );

    const unclosed40 = "@(".repeat(40);
    const unclosedRes = await sh.exec(`__glob match e ${quote(unclosed40)} ${quote(unclosed40)}`);
    assert.equal(unclosedRes.exitCode, 0);
    assert.equal(unclosedRes.stdout, "match\n");

    // strip-suffix-greedy and replace-all with nested `!(...)` share one DP memo table.
    const q8 = buildQ(8);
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

    await assertLinearScaling(
      "PR #22 nested !(...) strip-suffix-greedy",
      () => sh.exec(`__glob strip-suffix-greedy e ${quote(q8)} ${quote("ab".repeat(3))}`),
      () => sh.exec(`__glob strip-suffix-greedy e ${quote(q8)} ${quote("ab".repeat(12))}`),
      3,
      { wantSmallExit: 0, wantLargeExit: 0 },
    );
    await assertLinearScaling(
      "PR #22 nested !(...) replace-all",
      () => sh.exec(`__glob replace-all e ${quote(q8)} ${quote("ab".repeat(3))} ${quote("X")}`),
      () => sh.exec(`__glob replace-all e ${quote(q8)} ${quote("ab".repeat(12))} ${quote("X")}`),
      3,
      { wantSmallExit: 0, wantLargeExit: 0 },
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

    await assertLinearScaling(
      "PR #22 nullable capture loop",
      () => sh.exec(`__regex ere b ${quote("(a*)*\\1")}`, { stdin: "a".repeat(20) + "\n" }),
      () => sh.exec(`__regex ere b ${quote("(a*)*\\1")}`, { stdin: "a".repeat(80) + "\n" }),
      20,
      { wantSmallExit: 0, wantLargeExit: 0 },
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

      await assertLinearScaling(
        `PR #22 ${label}`,
        () => sh.exec(`__regex ere D ${quote(gen(n))}`, { stdin: "a\n" }),
        () => sh.exec(`__regex ere D ${quote(gen(n * 4))}`, { stdin: "a\n" }),
        n,
        { wantSmallExit: 2, wantLargeExit: 2 },
      );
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
