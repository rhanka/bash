// L9b S4 parity replay: strict cases diff empty; Group D cases 11-12 are
// excluded here under the local P-L9b-9 row (errata E2: exclusions.json is
// conductor-owned) and asserted directly in test/l9b-s4-tee.test.mjs.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const S4_EXCLUSIONS = {
  divergences: { ...baseExclusions.divergences, "P-L9b-9": "upstream-defect" },
  cases: {
    "l9b-s4/11-tee-dash": "P-L9b-9",
    "l9b-s4/12-tee-write-errors": "P-L9b-9",
    ...baseExclusions.cases,
  },
};

defineParityTests({
  adapter,
  casesDir: path("../cases/l9b-s4"),
  snapshotsDir: path("../cases/l9b-s4"),
  exclusions: S4_EXCLUSIONS,
  reportPath: path("../../tmp/parity-report-l9b-s4.json"),
});
