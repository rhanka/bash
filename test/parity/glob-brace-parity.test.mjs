import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/glob-brace-parity"),
  snapshotsDir: path("../cases/glob-brace-parity"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-glob-brace-parity.json"),
});
