import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: sentropic,
  casesDir: path("../cases/l9a2-s6-fix"),
  snapshotsDir: path("../cases/l9a2-s6-fix"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9a2-s6-fix.json"),
});

test("l9a2-s6-fix direct: the command line is joined only for a format that expands %C", async () => {
  const b = new Bash({ executionLimits: { maxStringLength: 12 } });
  const plain = await b.exec("\"time\" -f '%M' true 1234567890");
  assert.deepEqual([plain.exitCode, plain.stdout, plain.stderr], [0, "", "0\n"]);
  const escaped = await b.exec("\"time\" -f '%%M' true 1234567890");
  assert.deepEqual([escaped.exitCode, escaped.stdout, escaped.stderr], [0, "", "%0\n"]);
  const joined = await b.exec("\"time\" -f '%C' echo 1234567890");
  assert.equal(joined.exitCode, 126);
  assert.equal(joined.stderr, "bash: word expansion: string length limit exceeded (12 bytes)\n");
});

test("l9a2-s6-fix direct: a long format charges work per directive and resumes its report", async () => {
  const format = "%e%M|".repeat(300);
  const b = new Bash();
  const long = await b.exec(`"time" -f '${format}' sleep 0.5`);
  assert.deepEqual([long.exitCode, long.stdout, long.stderr], [0, "", `${"0.500|".repeat(300)}\n`]);
  const written = await b.exec(`"time" -o /long.txt -f '${format}' sleep 0.25; cat /long.txt`);
  assert.deepEqual([written.exitCode, written.stderr, written.stdout], [0, "", `${"0.250|".repeat(300)}\n`]);

  const metered = new Bash({ executionLimits: { maxWorkUnits: 1_000 } });
  const capped = await metered.exec(`"time" -f '${"%M".repeat(4096)}' sleep 0`);
  assert.equal(capped.exitCode, 126);
});

test("l9a2-s6-fix direct: yields keep the timed status and the complete report", async () => {
  const b = new Bash();
  const literal = "a".repeat(600);
  const lit = await b.exec(`"time" -f '${literal}' sh -c 'exit 7'`);
  assert.deepEqual([lit.exitCode, lit.stdout, lit.stderr], [7, "", `${literal}\n`]);
  const arg = "x".repeat(600);
  const joined = `sh -c exit 7 ${arg}`;
  const cmd = await b.exec(`"time" -f '%C%C' sh -c 'exit 7' ${arg}`);
  assert.deepEqual([cmd.exitCode, cmd.stdout, cmd.stderr], [7, "", `${joined}${joined}\n`]);
});
