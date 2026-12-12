import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";
import { InMemoryFs } from "../../host/index.js";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter: {
    ...adapter,
    create: ({ files, ...init }) => adapter.create({
      ...init,
      engine: { ...init.engine, fs: new InMemoryFs(files) },
    }),
  },
  casesDir: path("../cases/train2-fix"),
  snapshotsDir: path("../cases/train2-fix"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-train2-fix.json"),
});
