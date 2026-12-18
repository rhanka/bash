// SZ-BC2 §4.2. Opt-in probes only. B2 owns CI wiring and runner records.
import { assertOracle, M1_EXPECT, M1_SOURCE, WARMUP_CALLS, WARM_CALLS, WARM_MS } from "./workloads.mjs";
import { median } from "./speed-gate.mjs";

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
