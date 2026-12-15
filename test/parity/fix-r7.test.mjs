import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/fix-r7"),
  snapshotsDir: path("../cases/fix-r7"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-fix-r7.json"),
});
