import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/bracket-expand"),
  snapshotsDir: path("../cases/bracket-expand"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-bracket-expand.json"),
});
