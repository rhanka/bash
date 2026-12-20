import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/szbc2-s5c3"),
  snapshotsDir: path("../cases/szbc2-s5c3"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-szbc2-s5c3.json"),
});
