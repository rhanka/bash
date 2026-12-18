import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = relative => fileURLToPath(new URL(relative, import.meta.url));

// S17 pins its parent paths natively. Run that script alongside the S13
// archive round trip. The other tar groups run in their registration tests.
for (const slice of [13, 17]) {
  const casesDir = path(`../cases/l16a1-s${slice}`);
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir, exclusions: {},
    reportPath: path(`../../tmp/parity-report-l16a1-s13-${slice}.json`),
  });
}
