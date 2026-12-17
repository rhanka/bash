import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l9c-s5"),
  snapshotsDir: path("../cases/l9c-s5"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9c-s5.json"),
});
