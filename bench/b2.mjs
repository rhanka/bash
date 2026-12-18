// SZ-BC2 §4.2. Import the fixture in the child to keep the 329 kB input out of argv.
import { B1_METRICS, measureBatch, runB1Probes, sampleWarm } from "./b1.mjs";
import { M4 } from "./m4.mjs";
import { assertOracle, WARMUP_CALLS, WARM_CALLS, WARM_MS } from "./workloads.mjs";

export function m4Program(url, id) {
  if (!Object.hasOwn(M4, id)) throw new Error("unknown M4 workload");
  return [
    `const { Bash } = await import(${url});`,
    `const { prepareM4 } = await import(${JSON.stringify(new URL("./m4.mjs", import.meta.url))});`,
    `const { bash, script, stdout } = await prepareM4(Bash, "${id}");`,
    assertOracle.toString(),
    `const check = r => assertOracle(r, {stdout, stderr: "", exitCode: 0}, "${id}");`,
    `await (${sampleWarm})(bash, script, check, "${id}", ${WARMUP_CALLS}, ${WARM_CALLS}, ${WARM_MS});`,
  ].join("\n");
}

export function measureAdditional(entries, run, prRoot) {
  const urls = Object.fromEntries(entries);
  const { rows, rssSeeds } = runB1Probes({ oursUrl: urls.ours, baseUrl: urls.base, refUrl: urls.ref, run, prRoot });
  for (const id of Object.keys(M4)) {
    rows[id] = measureBatch(entries, id, url => m4Program(url, id), run, prRoot);
  }
  return { rows, rssSeeds };
}

export const ADDITIONAL = Object.freeze({
  ...B1_METRICS,
  ...Object.fromEntries(Object.entries(M4).map(([id, { ratioCap, absolute }]) =>
    [id, { ratioCap, absolute, floor: "ms", recorded: null }])),
});
