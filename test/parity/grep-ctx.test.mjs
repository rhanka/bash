import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/grep-ctx"),
  snapshotsDir: path("../cases/grep-ctx"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-grep-ctx.json"),
});
