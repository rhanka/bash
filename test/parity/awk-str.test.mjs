import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "../../host/index.js";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
defineParityTests({
  adapter,
  casesDir: path("../cases/awk-str"),
  snapshotsDir: path("../cases/awk-str"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-awk-str.json"),
});
test("index and split are charged per byte scanned", async () => {
  for (const [call, code] of [["length(s)", 0], ['index(s, t "b")', 126], ['split(s, q, t "b")', 126]]) {
    const bash = new Bash({ executionLimits: { maxWorkUnits: 2000 } });
    const r = await bash.exec(`awk 'BEGIN { s="a"; for (i=0;i<17;i++) { t=s; s=s s } print ${call} }'`);
    assert.equal(r.exitCode, code, call);
  }
});
