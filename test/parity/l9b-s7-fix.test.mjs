import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

// Round-3 review findings B1-B4, replayed against black-box snapshots of just-bash 3.6.0.
defineParityTests({
  adapter,
  casesDir: path("../cases/l9b-s7-fix"),
  snapshotsDir: path("../cases/l9b-s7-fix"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l9b-s7-fix.json"),
});
