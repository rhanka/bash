import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import shell from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s16");

test("35-packing matches its recorded case hash", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((entry) => entry.id), ["l16a1-s16/35-packing"]);
  const [entry] = cases;
  const file = join(casesDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.equal(snap.steps.length, entry.obj.steps.length);
});

// The native slice tests exercise the wire prefix until S13 registers tar.
const adapter = {
  name: shell.name,
  version: shell.version,
  async create(init) {
    const session = await shell.create(init);
    try {
      const probe = await session.exec({ script: "command -v tar" });
      if (probe.exitCode === 0 && probe.stdout.trim() !== "") return session;
    } catch (error) {
      await session.dispose();
      throw error;
    }
    await session.dispose();
    const error = new Error("Full 35-packing replay requires S13 tar registration");
    error.code = "UNSUPPORTED";
    throw error;
  },
};

defineParityTests({
  adapter,
  casesDir,
  snapshotsDir: casesDir,
  exclusions: { divergences: {}, cases: {} },
  reportPath: path("../../tmp/parity-report-l16a1-s16.json"),
});
