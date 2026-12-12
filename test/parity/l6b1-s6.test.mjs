import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l6b1"),
  snapshotsDir: path("../cases/l6b1"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l6b1-s6.json"),
});
