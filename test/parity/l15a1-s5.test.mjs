// Replay of the S5 query cases (lot L15a-1 §5.3, §5.4: the arithmetic operators `+ - * / %` and the
// precedence ladder they open). `jq_core` has test-only linkage until S10, so the shell cannot run these
// steps yet: the query proof is `jq_core::tests` (native), which replays the same snapshots byte for byte
// through the lexer, the parser and the evaluator. The adapter probes for the registered command and
// reports every case as not covered while it is absent, so the snapshots stay gated by the freshness test
// below and become a strict replay the day S10 lands. Cases 16–18 are recorded here for S5b and stay in
// the same gate.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import shell from "../../harness/parity/sentropic-adapter.mjs";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const CASES = path("../cases/l15a1-s5");

const adapter = {
  name: shell.name,
  version: shell.version,

  async create(init) {
    const session = await shell.create(init);
    const probe = await session.exec({ script: "command -v jq" });
    if (probe.exitCode === 0 && probe.stdout.trim() !== "") return session;
    await session.dispose();
    const error = new Error("jq is registered at S10: the query proof of this slice is jq_core::tests");
    error.code = "UNSUPPORTED";
    throw error;
  },
};

test("recorded snapshots are current", () => {
  const { cases, invalid } = loadCases(CASES);
  assert.deepEqual(invalid.map((i) => i.message), [], "invalid case files");
  assert.notEqual(cases.length, 0, "no case files");
  for (const entry of cases) {
    const file = join(CASES, `${entry.snapRel}.snap.json`);
    const snap = JSON.parse(readFileSync(file, "utf8"));
    assert.equal(snap.case, entry.id, `${entry.id}: snapshot case`);
    assert.equal(snap.caseHash, entry.hash, `${entry.id}: stale snapshot, re-record it`);
    assert.equal(snap.status, "recorded", `${entry.id}: snapshot status`);
    assert.equal(snap.engine.name, "just-bash", `${entry.id}: recorded engine`);
    assert.equal(snap.steps.length, entry.obj.steps.length, `${entry.id}: one snapshot per step`);
  }
});

defineParityTests({
  adapter,
  casesDir: CASES,
  snapshotsDir: CASES,
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-l15a1-s5.json"),
});
