import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/jq-math-extra"),
  snapshotsDir: path("../cases/jq-math-extra"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-jq-math-extra.json"),
});
