import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s4");
const { cases, invalid } = loadCases(casesDir);
const flags = {
  gunzip: "cfkqv",
  gzip: "cdfklnqrtv19",
  zcat: "fqv",
};

test("A4 covers usage, reports, flag probes and review regressions", () => {
  assert.deepEqual(invalid, []);
  const ids = [
    "15-options", "16-reports", ...Object.keys(flags).map(name => `90-${name}-flags`),
    "91-quiet-test", "92-help-check",
  ];
  assert.deepEqual(cases.map(c => c.id).sort(), ids.map(id => `l16a1-s4/${id}`));
});

for (const entry of cases) {
  test(`${entry.id} matches the pinned input and coverage contract`, () => {
    const file = join(casesDir, entry.snapRel + ".snap.json");
    const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash);
    assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
    assert.equal(snap.status, "recorded");
    assert.equal(snap.steps.length, entry.obj.steps.length);
    const cmd = entry.id.match(/\/90-(\w+)-flags$/)?.[1];
    if (cmd) {
      const hits = [...flags[cmd]].map(f => `cmd:flag:${cmd}:-${f}`);
      assert.deepEqual(snap.coverage.filter(s => s.startsWith("cmd:flag:")), [...hits, "cmd:flag:head:-c"]);
    }
  });
}

// A4 tests the pre-registration behavior in cmd::parts::gz_options. When A5
// lands, even a broken registration must run the full shell replay and fail.
if (existsSync(path("../../kernel/src/cmd/gzip.rs"))) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s4.json"),
  });
}
