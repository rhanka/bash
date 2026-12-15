import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/bc0-fix-r3"),
  snapshotsDir: path("../cases/bc0-fix-r3"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-bc0-fix-r3.json"),
});
