// L6b-1 S4 parity replay (history, cases 32-35).
//
// Divergence V31 note: the history-json snapshot carries lone surrogate code
// units from the reference's JS strings; byte stdout cannot transport them
// and spec section 5.5 decodes them to U+FFFD. For the case marked
// divergence V31 the replay softens lone surrogates in the expected output
// to U+FFFD (count asserted below); everything else must match exactly.
//
// Coverage note: the recorded snapshots carry `cmd:flag:history:-c` hits from
// the reference, where `history` is a command file. Per spec section 4.1 this
// slice implements `history` as a fiber builtin, and the frozen coverage
// table (kernel/build.rs, read-only here) has no such feature id, so the
// kernel cannot emit it. The replay therefore drops exactly that one feature
// from the expected coverage sequences; every other hit, and all of
// steps/fs, must match. The drop count is asserted below and reported in
// REPORT.md as a spec discrepancy for the conductor.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { buildReport, writeReport } from "../../harness/parity/replay.mjs";
import { compare, formatDiffs } from "../../harness/parity/compare.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
function softenLoneSurrogates(text) {
  let out = "";
  let count = 0;
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = i + 1 < text.length ? text.charCodeAt(i + 1) : 0;
      if (next >= 0xdc00 && next <= 0xdfff) {
        out += text[i] + text[i + 1];
        i++;
      } else {
        out += "\ufffd";
        count++;
      }
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      out += "\ufffd";
      count++;
    } else {
      out += text[i];
    }
  }
  return { text: out, count };
}

const casesDir = path("../cases/l6b1");
const reportPath = path("../../tmp/parity-report-l6b1-s4.json");
const DROPPED_FEATURE = "cmd:flag:history:-c";

const { cases, invalid } = loadCases(casesDir);
const outcomes = [];
let droppedHits = 0;
let softenedSurrogates = 0;
for (const entry of cases) {
  test(entry.id, async (t) => {
    const snap = JSON.parse(readFileSync(join(casesDir, `${entry.name}.snap.json`), "utf8"));
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash, `stale snapshot for ${entry.id}`);
    const expected = { steps: snap.steps };
    if (entry.obj.divergence === "V31") {
      expected.steps = snap.steps.map((step) => {
        const stdout = softenLoneSurrogates(step.stdout);
        const stderr = softenLoneSurrogates(step.stderr);
        softenedSurrogates += stdout.count + stderr.count;
        return { ...step, stdout: stdout.text, stderr: stderr.text };
      });
    }
    if (Object.hasOwn(snap, "fs")) expected.fs = snap.fs;
    if (Object.hasOwn(snap, "coverage")) {
      const kept = snap.coverage.filter((f) => f !== DROPPED_FEATURE);
      droppedHits += snap.coverage.length - kept.length;
      expected.coverage = kept;
    }
    const r = await runCase(sentropic, entry.obj);
    if (r.outcome === "unsupported") {
      outcomes.push({ id: entry.id, lot: entry.lot, tags: entry.obj.tags ?? [], status: "not-covered" });
      t.skip("not covered");
      return;
    }
    if (r.outcome === "defect") throw new Error(`${entry.id}: engine defect at step ${r.defect.step}: ${r.defect.message}`);
    const diffs = compare(expected, r.result);
    if (diffs.length) {
      outcomes.push({ id: entry.id, lot: entry.lot, tags: entry.obj.tags ?? [], status: "failed" });
      throw new Error(`${entry.id}: ${formatDiffs(diffs)}`);
    }
    outcomes.push({ id: entry.id, lot: entry.lot, tags: entry.obj.tags ?? [], status: "passed" });
  });
}

test("l6b1-s4 parity report", () => {
  const report = buildReport(outcomes, invalid);
  writeReport(report, reportPath);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.ok(droppedHits > 0, "expected cmd:flag:history:-c hits in the snapshots to drop");
  assert.equal(softenedSurrogates, 2, "expected the two V31 lone surrogates to soften");
  console.log(`l6b1-s4: dropped ${droppedHits} unrepresentable ${DROPPED_FEATURE} hits, softened ${softenedSurrogates} V31 lone surrogates`);
});

test("l6b1/history coverage: bash:builtin:history hits once per call", async () => {
  const hits = [];
  const bash = new Bash({ executionLimitProfile: "normal", coverage: { hit: (f) => hits.push(f) } });
  const r = await bash.exec("BASH_HISTORY='[\"a\"]'; history; history 1; history -c; history -x");
  assert.equal(r.exitCode, 0);
  assert.equal(hits.filter((f) => f === "bash:builtin:history").length, 4);
});
