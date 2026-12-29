import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { evaluatePilotGate } from "./timing.mjs";

export function runPilotGate(args) {
  try {
    const { values } = parseArgs({
      args,
      options: { profile: { type: "string" }, gate: { type: "boolean" }, evidence: { type: "string" } },
    });
    if (!values.evidence) throw new Error("Required option --evidence <path> is missing");
    if (values.profile !== "jq-yq" || values.gate !== true) {
      throw new Error("Usage: node tools/lazy/pilot.mjs --profile jq-yq --gate --evidence <path>");
    }
    return evaluatePilotGate(JSON.parse(readFileSync(values.evidence, "utf8")));
  } catch (error) {
    return { pass: false, failures: [error.message], summary: { runs: [] } };
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { pass, failures, summary } = runPilotGate(process.argv.slice(2));
  const runCount = summary.runs.filter((run) => run.pass).length;
  console.log(`jq-yq pilot gate ${pass ? "passed" : "failed"} (${runCount}/${summary.runs.length} recorded runs passed)`);
  const timings = [];
  const sizes = [];
  for (const [index, run] of summary.runs.entries()) {
    for (const [cohort, commands] of Object.entries(run.cohorts)) {
      for (const [command, { control, pilot, incrementalP95Ms }] of Object.entries(commands)) {
        if (!control && !pilot) continue;
        const ms = (value) => value === undefined ? "—" : value.toFixed(2);
        timings.push({ run: index + 1, cohort, command,
          "control p50": ms(control?.p50), "control p95": ms(control?.p95),
          "pilot p50": ms(pilot?.p50), "pilot p95": ms(pilot?.p95), "Δ p95": ms(incrementalP95Ms) });
      }
    }
    for (const [encoding, { control, pilot }] of Object.entries(run.sizes)) {
      sizes.push({ run: index + 1, encoding, "control eager": control.eagerBytes, "control total": control.totalBytes,
        "pilot eager": pilot.eagerBytes, "pilot total": pilot.totalBytes });
    }
  }
  console.log("Paired timings (ms)");
  if (timings.length) console.table(timings);
  else console.log("No complete timing series recorded.");
  console.log("Compressed graph sizes (bytes)");
  if (sizes.length) console.table(sizes);
  else console.log("No complete size measurements recorded.");
  for (const failure of failures) console.error(failure);
  process.exitCode = pass ? 0 : 1;
}
