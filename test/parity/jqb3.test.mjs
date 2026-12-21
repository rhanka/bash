import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/jqb3"),
  snapshotsDir: path("../cases/jqb3"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-jqb3.json"),
});
