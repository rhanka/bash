import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l16a1-s19");

test("A19 pins file replacement, retention and the sole surviving gzip member", () => {
  const { cases, invalid } = loadCases(casesDir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map(c => c.id), ["l16a1-s19/38-files"]);
  const [entry] = cases;
  const file = join(casesDir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.steps.map(s => [s.exitCode, s.stderr]), [[0, ""], [0, ""]]);
  assert.deepEqual(Object.keys(snap.fs), ["/b.gz"]);
  const member = snap.fs["/b.gz"];
  assert.equal(member.kind, "file");
  assert.equal(member.mode, 0o644);
  const bytes = Buffer.from(member.content.base64, "base64");
  assert.equal(bytes.readUInt32LE(bytes.length - 4), Buffer.byteLength(entry.obj.files["/b"]));
});

// Native tests exercise the VFS now. A5 registers the actual command frame.
if (existsSync(path("../../kernel/src/cmd/gzip.rs"))) {
  const { default: adapter } = await import("../../harness/parity/sentropic-adapter.mjs");
  defineParityTests({
    adapter, casesDir, snapshotsDir: casesDir,
    exclusions: { divergences: {}, cases: {} },
    reportPath: path("../../tmp/parity-report-l16a1-s19.json"),
  });
}
