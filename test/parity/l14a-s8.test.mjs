import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l14a-s8");
defineParityTests({
  adapter,
  casesDir,
  snapshotsDir: casesDir,
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l14a-s8.json"),
});
