// L6b-1 S4 parity replay (history, cases 32-35 plus the depth and
// astral-string fix-round cases).
//
// Divergence V36 note: the history-json and history-astral-string snapshots
// carry lone surrogate code units from the reference's JS strings; byte
// stdout cannot transport them and spec section 5.5 decodes them to U+FFFD.
// For cases marked divergence V36 the replay softens lone surrogates in the
// expected output to U+FFFD (count asserted below); everything else must
// match exactly.
//
// Depth note (V37): the history-depth snapshot lists the 300-deep entries
// the reference accepts; the kernel scanner cap lists nothing there. The
// replay removes exactly those two entry blocks from the expected stdout
// (count asserted below); the shallow block must still match.
//
// Coverage note (V38): the recorded snapshots carry `cmd:flag:history:-c`
// hits from the reference, where `history` is a command file. Per spec
// section 4.1 this slice implements `history` as a fiber builtin, and the
// frozen coverage table (kernel/build.rs, read-only here) has no such
// feature id, so the kernel cannot emit it. The replay therefore drops
// that feature only from the two V38 snapshots, with a fixed count per case.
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
const V38_HITS = new Map([
  ["l6b1/history-clear", 5],
  ["l6b1/history-empty", 3],
]);
const S4_CASES = new Set([
  ...V38_HITS.keys(),
  "l6b1/history-astral-string",
  "l6b1/history-depth",
  "l6b1/history-json",
  "l6b1/history-list",
]);

function removeBlock(text, needle, replacement) {
  if (!text.includes(needle)) return { text, count: 0 };
  return { text: text.replace(needle, replacement), count: 1 };
}

const DEPTH_BLOCKS = [
  ["DEEP\n    1  7\n", "DEEP\n"],
  ["MIX\n    1  a\n    2  7\n    3  b\n", "MIX\n"],
];

const { cases, invalid } = loadCases(casesDir);
const replay = cases.filter((entry) => S4_CASES.has(entry.id));
const invalidS4 = invalid.filter((entry) => S4_CASES.has(entry.id));
assert.deepEqual(invalidS4, [], "invalid S4 cases");
assert.deepEqual(new Set(replay.map((entry) => entry.id)), S4_CASES, "missing S4 cases");
const outcomes = [];
let softenedSurrogates = 0;
let depthBlocksRemoved = 0;
for (const entry of replay) {
  test(entry.id, async (t) => {
    const snap = JSON.parse(readFileSync(join(casesDir, `${entry.name}.snap.json`), "utf8"));
    assert.equal(snap.case, entry.id);
    assert.equal(snap.caseHash, entry.hash, `stale snapshot for ${entry.id}`);
    const expected = { steps: snap.steps };
    if (entry.obj.divergence === "V36") {
      expected.steps = snap.steps.map((step) => {
        const stdout = softenLoneSurrogates(step.stdout);
        const stderr = softenLoneSurrogates(step.stderr);
        softenedSurrogates += stdout.count + stderr.count;
        return { ...step, stdout: stdout.text, stderr: stderr.text };
      });
    }
    if (entry.obj.divergence === "V37") {
      expected.steps = snap.steps.map((step) => {
        let stdout = step.stdout;
        for (const [needle, replacement] of DEPTH_BLOCKS) {
          const removed = removeBlock(stdout, needle, replacement);
          stdout = removed.text;
          depthBlocksRemoved += removed.count;
        }
        return { ...step, stdout };
      });
    }
    if (Object.hasOwn(snap, "fs")) expected.fs = snap.fs;
    if (Object.hasOwn(snap, "coverage")) expected.coverage = snap.coverage;
    const expectedHits = V38_HITS.get(entry.id);
    assert.equal(entry.obj.divergence === "V38", expectedHits !== undefined, `${entry.id}: V38 registration`);
    if (entry.obj.divergence === "V38") {
      assert.ok(Array.isArray(snap.coverage), `${entry.id}: missing V38 coverage`);
      expected.coverage = snap.coverage.filter((feature) => feature !== DROPPED_FEATURE);
      assert.equal(snap.coverage.length - expected.coverage.length, expectedHits, `${entry.id}: V38 hit count`);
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
  const report = buildReport(outcomes, invalidS4);
  writeReport(report, reportPath);
  assert.equal(report.cases, S4_CASES.size);
  assert.equal(report.failed, 0);
  assert.equal(report.notCovered, 0);
  assert.equal(softenedSurrogates, 9, "expected 2 history-json plus 7 astral-string V36 lone surrogates to soften");
  assert.equal(depthBlocksRemoved, 2, "expected the two V37 deep entry blocks to be removed");
  console.log(`l6b1-s4: softened ${softenedSurrogates} V36 lone surrogates, removed ${depthBlocksRemoved} V37 deep blocks`);
});

test("l6b1/history coverage: bash:builtin:history hits once per call", async () => {
  const hits = [];
  const bash = new Bash({ executionLimitProfile: "normal", coverage: { hit: (f) => hits.push(f) } });
  const r = await bash.exec("BASH_HISTORY='[\"a\"]'; history; history 1; history -c; history -x");
  assert.equal(r.exitCode, 0);
  assert.equal(hits.filter((f) => f === "bash:builtin:history").length, 4);
});
