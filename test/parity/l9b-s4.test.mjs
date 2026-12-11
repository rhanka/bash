import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l9b-s4"),
  snapshotsDir: path("../cases/l9b-s4"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9b-s4.json"),
});
