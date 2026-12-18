// SZ-BC2 §4.2. Import the fixture in the child to keep the 329 kB input out of argv.
import { B1_METRICS, DATA_FS, measureBatch, runB1Probes, sampleWarm } from "./b1.mjs";
import { M4 } from "./m4.mjs";
import { decideSpeed } from "./speed-gate.mjs";
import { METRICS, OPEN_BREACH_CEILING, RECORDED, assertOracle, WARMUP_CALLS } from "./workloads.mjs";

export function m4Program(url, id, role) {
  const { count, windowMs, slowCount, slowWindowMs } = DATA_FS;
  if (!Object.hasOwn(M4, id)) throw new Error("unknown M4 workload");
  return [
    `const { Bash } = await import(${url});`,
    `const { prepareM4 } = await import(${JSON.stringify(new URL("./m4.mjs", import.meta.url))});`,
    `const { bash, script, stdout } = await prepareM4(Bash, "${id}");`,
    assertOracle.toString(),
    `const check = r => assertOracle(r, {stdout, stderr: "", exitCode: 0}, "${id}");`,
    `await (${sampleWarm})(bash, script, check, "${id}", ${WARMUP_CALLS}, ${count}, ${windowMs}, ${slowCount}, ${role === "ref" ? slowWindowMs : 0});`,
  ].join("\n");
}

export function measureAdditional(entries, run, prRoot) {
  const urls = Object.fromEntries(entries);
  const { rows, rssSeeds } = runB1Probes({ oursUrl: urls.ours, baseUrl: urls.base, refUrl: urls.ref, run, prRoot });
  for (const id of Object.keys(M4)) {
    rows[id] = measureBatch(entries, id, (url, role) => m4Program(url, id, role), run, prRoot);
  }
  return { rows, rssSeeds };
}

export const ADDITIONAL = Object.freeze({
  ...B1_METRICS,
  ...Object.fromEntries(Object.entries(M4).map(([id, { ratioCap, absolute }]) =>
    [id, { ratioCap, absolute, floor: "ms", recorded: null }])),
});

// Independent of the observed keys so deleting a workload cannot shrink the gate.
export const REQUIRED = Object.freeze([
  "M1", "M2", "M3a", "M3bF", "M3bW", "M4_grep", "M4_sed", "M4_awk", "M4_sort", "M5", "M1c",
]);
// B3 freezes the proposed entries alongside the existing runner values.
export const CAPS = Object.freeze({
  ...METRICS, M2_fam2: {},
  ...Object.fromEntries(Object.entries(ADDITIONAL).map(([id, cap]) =>
    [id, { ...cap, recorded: RECORDED[id] ?? cap.recorded }])),
});

export function judgeRequired(rows, caps = CAPS, ceilings = OPEN_BREACH_CEILING) {
  for (const id of REQUIRED) {
    const cap = caps[id];
    if (!cap || cap.provisional || !(cap.ratioCap > 0) || !(cap.absolute > 0)) throw new Error("missing cap " + id);
    for (const key of ["ours", "ref", "base", "baseP95"]) {
      const value = rows[id]?.[key];
      if (!Number.isFinite(value) || value <= 0) throw new Error(`missing or invalid ${id}.${key}`);
    }
  }
  const decision = decideSpeed(rows, caps, ceilings);
  decision.pending = REQUIRED.filter(id => caps[id].recorded == null);
  // Recording a complete table can pass the bench job. A release needs
  // frozen reference bands and no outstanding breaches (SZ-BC2 §§4.2, 6.1).
  decision.releaseReady = decision.verdict === "pass" && !decision.pending.length && !decision.openBreaches.length;
  return decision;
}

// Only propose records from a complete non-void attempt. Never judge a
// reference against its own reading or replace an existing breach pin.
export function baselineProposal(rows, decision, caps = CAPS, ceilings = OPEN_BREACH_CEILING) {
  if (decision.verdict === "void") return null;
  const recorded = {}, breachCeilings = {};
  for (const id of REQUIRED) {
    const { base, ref } = rows[id];
    const cap = caps[id];
    if (cap.recorded == null) recorded[id] = ref;
    if (ceilings[id] == null && (base > cap.absolute || base / Math.max(ref, cap.floorRef ?? 0) > cap.ratioCap)) {
      breachCeilings[id] = base;
    }
  }
  return { recorded, breachCeilings };
}

export function runAttempts(measure) {
  for (let attempt = 1; ; attempt++) {
    const { rows, rssSeeds } = measure(attempt);
    const decision = judgeRequired(rows);
    if (decision.verdict !== "void" || attempt === 4) return { attempt, rows, rssSeeds, decision };
  }
}
