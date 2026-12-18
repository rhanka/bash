// SZ-BC2 §4.2. Opt-in probes only. B2 owns CI wiring and runner records.
import { assertOracle, M1_EXPECT, M1_SOURCE, WARMUP_CALLS, WARM_CALLS, WARM_MS } from "./workloads.mjs";
import { median, p95 } from "./speed-gate.mjs";
import { runChild } from "./run.mjs";

export const M3B = Object.freeze({
  F: `for i in ${Array.from({ length: 1000 }, (_, i) => i + 1).join(" ")}; do true; done`,
  W: "i=0; while [[ $i != 1000 ]]; do i=$((i+1)); done",
});

// Serialized into the child with assertOracle. Both loops are silent on success.
// The last literal in F and final counter in W witness work without a timed echo.
async function sampleLoop(Bash, script, form, warmup, count, windowMs) {
  const bash = new Bash();
  const expect = { stdout: "", stderr: "", exitCode: 0 };
  function check(result) {
    assertOracle(result, expect, form);
    if (result.env?.i !== "1000") throw new Error(form + " did not finish 1000 iterations");
  }
  for (let i = 0; i < warmup; i++) check(await bash.exec(script));
  if (globalThis.gc) { globalThis.gc(); await new Promise(setImmediate); }
  const samples = [];
  const start = performance.now();
  do {
    const before = performance.now();
    const result = await bash.exec(script);
    const ms = performance.now() - before;
    check(result);
    if (!Number.isFinite(ms) || ms <= 0) throw new Error(form + " invalid duration");
    samples.push(ms);
  } while (samples.length < count || performance.now() - start < windowMs);
  console.log(JSON.stringify({ samples, elapsed: performance.now() - start }));
}

// Like engineProgram, url is the runner's JSON-quoted staged entry URL.
export function m3bProgram(url, form) {
  if (!Object.hasOwn(M3B, form)) throw new Error("unknown M3b form");
  return [
    `const { Bash } = await import(${url});`,
    assertOracle.toString(),
    `await (${sampleLoop})(Bash, ${JSON.stringify(M3B[form])}, "M3b${form}", ${WARMUP_CALLS}, ${WARM_CALLS}, ${WARM_MS});`,
  ].join("\n");
}

// M5 uses the same first exec as M1. Read RSS before logging and keep the
// control a fresh, empty ESM process with no imports or engine construction.
export const EMPTY_RSS_PROGRAM = 'console.log(JSON.stringify({ kind: "empty", rss: process.memoryUsage().rss }));';

export function m5Program(url) {
  return [
    `const { Bash } = await import(${url});`,
    "const bash = new Bash();",
    `const result = await bash.exec(${JSON.stringify(M1_SOURCE)});`,
    assertOracle.toString(),
    `assertOracle(result, ${JSON.stringify(M1_EXPECT)}, "M5");`,
    'console.log(JSON.stringify({ kind: "full", rss: process.memoryUsage().rss }));',
  ].join("\n");
}

// One empty control per interleaved round, shared by the three engines.
// Keep seed medians visible. Pooling seeds or subtracting paired samples
// before taking medians changes the L2 estimator.
export function measureRss(entries, run, workspace) {
  const programs = entries.map(([name, url]) => [name, m5Program(url)]);
  programs.push(["empty", EMPTY_RSS_PROGRAM]);
  const seeds = [];
  for (const seed of [0x6c320001, 0x6c320002, 0x6c320003]) {
    const samples = Object.fromEntries(programs.map(([name]) => [name, []]));
    let state = seed;
    for (let round = 0; round < 30; round++) {
      const order = programs.slice();
      for (let i = order.length - 1; i > 0; i--) {
        state = (Math.imul(1664525, state) + 1013904223) >>> 0;
        const j = state % (i + 1);
        [order[i], order[j]] = [order[j], order[i]];
      }
      for (const [name, program] of order) {
        const result = JSON.parse(run(program, [], workspace));
        const kind = name === "empty" ? "empty" : "full";
        if (result?.kind !== kind || !Number.isSafeInteger(result.rss) || result.rss <= 0) {
          throw new Error(`M5 invalid ${name} RSS at seed ${seed}, round ${round + 1}`);
        }
        samples[name].push(result.rss);
      }
    }
    const empty = median(samples.empty);
    const full = Object.fromEntries(entries.map(([name]) => [name, median(samples[name])]));
    const delta = {};
    for (const [name] of entries) {
      delta[name] = full[name] - empty;
      if (delta[name] <= 0) throw new Error(`M5 non-positive ${name} RSS delta at seed ${seed}`);
    }
    seeds.push({ seed, empty, full, delta });
  }
  return seeds;
}

// Separate from METRICS until the runner records have been frozen.
const loopCap = Object.freeze({ ratioCap: 0.20, absolute: 1.5, floor: "ms", recorded: null });
export const B1_METRICS = Object.freeze({
  M3bF: loopCap,
  M3bW: loopCap,
  M5: { ratioCap: 0.28, absolute: 10_000_000, floor: "mem", recorded: null },
});

function positive(x) {
  return Number.isFinite(x) && x > 0;
}

// One duration per complete exec. The denominator is the same form's
// reference median, never the iteration count or a recorded runner value.
function row({ ours, base, ref }) {
  const values = { ours: median(ours), base: median(base), baseP95: p95(base), ref: median(ref) };
  if (!Object.values(values).every(positive)) throw new Error("invalid B1 median or base p95");
  const ratio = values.ours / values.ref;
  if (!positive(ratio)) throw new Error("invalid B1 ratio");
  return { ...values, ratio };
}

function measureLoop(entries, form, run, workspace) {
  const pooled = Object.fromEntries(entries.map(([name]) => [name, []]));
  for (let round = 0; round < entries.length; round++) {
    for (const [name, url] of entries.slice(round).concat(entries.slice(0, round))) {
      const batch = JSON.parse(run(m3bProgram(url, form), ["--expose-gc"], workspace));
      if (!Array.isArray(batch?.samples) || batch.samples.length < WARM_CALLS ||
          !Number.isFinite(batch.elapsed) || batch.elapsed < WARM_MS || !batch.samples.every(positive)) {
        throw new Error(`invalid M3b${form} batch for ${name} in round ${round + 1}`);
      }
      for (const ms of batch.samples) pooled[name].push(ms);
    }
  }
  return row(pooled);
}

// Opt in with the staged, JSON-quoted URLs used in run.mjs. Invalid probes
// throw before any partial rows can be reported. No gate or default invocation.
export function runB1Probes({ oursUrl, baseUrl, refUrl, prRoot, run = runChild }) {
  const entries = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]];
  if (entries.some(([, url]) => typeof url !== "string" || !url.trim()) || new Set(entries.map(([, url]) => url)).size !== entries.length) {
    throw new Error("B1 requires three distinct staged entries");
  }
  const rssSeeds = measureRss(entries, run, prRoot);
  const M5 = row(Object.fromEntries(entries.map(([name]) => [name, rssSeeds.map(s => s.delta[name])])));
  const M3bF = measureLoop(entries, "F", run, prRoot);
  const M3bW = measureLoop(entries, "W", run, prRoot);
  return { kind: "info", rows: { M3bF, M3bW, M5 }, rssSeeds };
}
