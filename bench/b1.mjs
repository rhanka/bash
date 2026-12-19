// SZ-BC2 §4.2. The runner adds these probes to the required table in B2.
import { assertOracle, M1_EXPECT, M1_SOURCE, WARMUP_CALLS, WARM_CALLS, WARM_MS } from "./workloads.mjs";
import { median, p95, relSpread } from "./speed-gate.mjs";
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
  await sampleWarm(bash, script, check, form, warmup, count, windowMs);
}

export const DATA_FS = Object.freeze({ count: 30, windowMs: 1500, slowCount: 10, slowWindowMs: 4000 });

export async function sampleWarm(bash, script, check, form, warmup, count, windowMs, slowCount, slowWindowMs = 0) {
  if (slowCount !== undefined) {
    const before = performance.now();
    const result = await bash.exec(script);
    if (performance.now() - before > 50) warmup = 5;
    check(result);
    warmup--;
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
    const elapsed = performance.now() - start;
    if (slowWindowMs && samples.length >= slowCount && elapsed >= slowWindowMs) break;
  } while (samples.length < count || performance.now() - start < windowMs);
  console.log(JSON.stringify({ samples, elapsed: performance.now() - start }));
}

// Like engineProgram, url is the runner's JSON-quoted staged entry URL.
export function m3bProgram(url, form) {
  if (!Object.hasOwn(M3B, form)) throw new Error("unknown M3b form");
  return [
    `const { Bash } = await import(${url});`,
    assertOracle.toString(), sampleWarm.toString(),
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

// The runner combines these caps with the legacy and M4 rows.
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
// The row also carries the relative spread of its own samples (ours and base),
// which the judge turns into the breach-row noise margin.
function row({ ours, base, ref }, label = "B1") {
  const values = { ours: median(ours), base: median(base), baseP95: p95(base), ref: median(ref) };
  if (!Object.values(values).every(positive)) throw new Error(`invalid ${label} median or base p95`);
  const ratio = values.ours / values.ref;
  if (!positive(ratio)) throw new Error(`invalid ${label} ratio`);
  return { ...values, ratio, oursSpread: relSpread(ours), baseSpread: relSpread(base) };
}

export function measureBatch(entries, id, program, run, workspace) {
  const dataFs = id.startsWith("M4_");
  const pooled = Object.fromEntries(entries.map(([name]) => [name, []]));
  const baseP95s = [];
  for (let round = 0; round < entries.length; round++) {
    for (const [name, url] of entries.slice(round).concat(entries.slice(0, round))) {
      const batch = JSON.parse(run(program(url, name), ["--expose-gc"], workspace));
      const minCount = dataFs ? DATA_FS.count : WARM_CALLS;
      const minMs = dataFs ? DATA_FS.windowMs : WARM_MS;
      const count = batch?.samples?.length;
      const slow = dataFs && name === "ref" && count >= DATA_FS.slowCount && batch.elapsed >= DATA_FS.slowWindowMs;
      if (!Array.isArray(batch?.samples) || !Number.isFinite(batch.elapsed) ||
          (!slow && (count < minCount || batch.elapsed < minMs)) || !batch.samples.every(positive)) {
        throw new Error(`invalid ${id} batch for ${name} in round ${round + 1}`);
      }
      if (dataFs) {
        pooled[name].push(median(batch.samples));
        if (name === "base") baseP95s.push(p95(batch.samples));
      } else {
        for (const ms of batch.samples) pooled[name].push(ms);
      }
    }
  }
  const result = row(pooled, dataFs ? id : "B1");
  if (dataFs) result.baseP95 = median(baseP95s);
  return result;
}

export function measureB1Row(entries, id, run, workspace) {
  if (id !== "M5") {
    const form = id.slice(-1);
    return { row: measureBatch(entries, id, url => m3bProgram(url, form), run, workspace) };
  }
  const rssSeeds = measureRss(entries, run, workspace);
  const samples = Object.fromEntries(entries.map(([name]) => [name, rssSeeds.map(s => s.delta[name])]));
  return { row: row(samples), rssSeeds };
}

// Invalid probes throw before any partial rows can be reported.
export function runB1Probes({ oursUrl, baseUrl, refUrl, prRoot, run = runChild }) {
  const entries = [["ours", oursUrl], ["base", baseUrl], ["ref", refUrl]];
  if (entries.some(([, url]) => typeof url !== "string" || !url.trim()) || new Set(entries.map(([, url]) => url)).size !== entries.length) {
    throw new Error("B1 requires three distinct staged entries");
  }
  const { row: M5, rssSeeds } = measureB1Row(entries, "M5", run, prRoot);
  const rows = { M3bF: measureB1Row(entries, "M3bF", run, prRoot).row,
    M3bW: measureB1Row(entries, "M3bW", run, prRoot).row, M5 };
  return { kind: "info", rows, rssSeeds };
}
