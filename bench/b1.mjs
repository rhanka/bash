// SZ-BC2 §4.2. Opt-in probes only. B2 owns CI wiring and runner records.
import { assertOracle, WARMUP_CALLS, WARM_CALLS, WARM_MS } from "./workloads.mjs";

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
