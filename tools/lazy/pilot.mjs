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
  for (const failure of failures) console.error(failure);
  process.exitCode = pass ? 0 : 1;
}
