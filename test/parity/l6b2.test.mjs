import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/l6b2-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/l6b2"),
  snapshotsDir: path("../cases/l6b2"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l6b2.json"),
});
