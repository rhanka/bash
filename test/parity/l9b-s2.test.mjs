// L9b S2 parity replay + Group D direct asserts (cases 32, 33, 36).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { defineParityTests, evaluateCase } from "../../harness/parity/replay.mjs";
import { runCase } from "../../harness/parity/run.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));

defineParityTests({
  adapter,
  casesDir: path("../cases/l9b-s2"),
  snapshotsDir: path("../cases/l9b-s2"),
  exclusions: {
    divergences: { ...baseExclusions.divergences },
    cases: {
      ...baseExclusions.cases,
      // Only step 7's `declare -p r` listing is deferred. Assignment is strict in step 6.
      "l9b-s2/22-printf-v-scope": "V37",
      // Group D (proposed S-L9b-4): §5.32 row 2 gives seq no output CmdLimit.
      // The whole output is built, then Fail::Output ends the exec with the
      // generic pipeline text, where the reference prints its per-command
      // "bash: seq: output size limit exceeded (25 bytes)". Divergent steps:
      // 0 and 2 (stderr text only; stdout, status 126 and limitName match).
      // Step 3 (date output cap, §5.32 row 6) is strict.
      "l9b-s2/33-seq-outputcap": "S-L9b-4",
      // Group D (proposed P-L9b-20): step 4, %Y of year 999 — the reference
      // prints 999, the kernel strftime pads to 0999. Divergent step: 4.
      "l9b-s2/32-date-civil-corners": "P-L9b-20",
      // Group D (P-L9b-16): steps 0-1 are JS-valid date strings outside the
      // closed grammar of section 5.8.1 (an RFC/GMT form and a six-digit
      // fraction); the reference parses both, the kernel answers invalid date.
      "l9b-s2/36-date-invalid-forms": "P-L9b-16",
    },
  },
  reportPath: path("../../tmp/parity-report-l9b-s2.json"),
});

// Exact per-step proof for a Group D case: divergent steps assert the kernel
// literals, every other step asserts snapshot equality, and the final fs
// diff asserts snapshot equality.
async function runGroupD(file, divergent) {
  const c = JSON.parse(readFileSync(path(`../cases/l9b-s2/${file}`), "utf8"));
  const snap = JSON.parse(readFileSync(path(`../cases/l9b-s2/${file.replace(".case.json", ".snap.json")}`), "utf8"));
  const r = await runCase(adapter, c);
  assert.equal(r.outcome, "ok", `${c.id}: ${r.outcome === "defect" ? r.defect.message : ""}`);
  assert.deepEqual(Object.keys(r.result.fs ?? {}), Object.keys(snap.fs ?? {}), `${c.id} fs keys`);
  assert.deepEqual(r.result.fs, snap.fs, `${c.id} final fs`);
  for (let i = 0; i < c.steps.length; i++) {
    const got = r.result.steps[i];
    if (Object.hasOwn(divergent, i)) {
      assert.deepEqual([got.stdout, got.stderr, got.exitCode], divergent[i], `${c.id} step ${i}: ${c.steps[i].script}`);
    } else {
      assert.deepEqual(got, snap.steps[i], `${c.id} step ${i} (unaffected, snapshot equality): ${c.steps[i].script}`);
    }
  }
  return { result: r.result, snap };
}

test("l9b-s2/22-printf-v-scope (V37): nameref assignment precedes the deferred listing", async () => {
  const { result, snap } = await runGroupD("22-printf-v-scope.case.json", {
    7: ["[newval][newval]\n", "bash: typeset: -p: invalid option\n", 2],
  });
  assert.deepEqual(result.steps[7].env, { ...snap.steps[7].env, "?": "2" });
});

test("l9b-s2/33-seq-outputcap (Group D S-L9b-4): steps 0,2 kernel text; 1,3 strict", async () => {
  const limitText = "bash: pipeline: total output size exceeded (>25 bytes), increase executionLimits.maxOutputSize\n";
  await runGroupD("33-seq-outputcap.case.json", {
    0: ["", limitText, 126],
    2: ["pre\n", limitText, 126],
  });
});

test("l9b-s2/32-date-civil-corners (Group D P-L9b-20): steps 0-3 strict, 4 kernel", async () => {
  await runGroupD("32-date-civil-corners.case.json", {
    4: ["0999-01-02\n", "", 0],
  });
});

test("l9b-s2/36-date-invalid-forms (Group D P-L9b-16): both steps invalid date", async () => {
  await runGroupD("36-date-invalid-forms.case.json", {
    0: ["[1]\n", "date: invalid date 'Thu, 01 Jan 1970 00:00:00 GMT'\n", 0],
    1: ["[1]\n", "date: invalid date '1970-01-01T00:00:00.123456Z'\n", 0],
  });
});

// Negative controls: strict replay with the row key removed must fail, and
// every diff path must lie inside the listed divergent steps.
test("Group D negative controls: strict replay fails only in divergent steps", async () => {
  const casesDir = path("../cases/l9b-s2");
  const { cases } = loadCases(casesDir);
  const rows = [
    ["l9b-s2/22-printf-v-scope", [7]],
    ["l9b-s2/33-seq-outputcap", [0, 2]],
    ["l9b-s2/32-date-civil-corners", [4]],
    ["l9b-s2/36-date-invalid-forms", [0, 1]],
  ];
  for (const [id, divergent] of rows) {
    const entry = cases.find((e) => e.id === id);
    assert.ok(entry, `${id} loaded`);
    const o = await evaluateCase({ adapter, entry, snapshotsDir: casesDir, exclusions: { divergences: {}, cases: {} } });
    assert.equal(o.status, "failed", `${id} strict replay must fail without its key`);
    assert.ok(o.paths?.length > 0, `${id} has diff paths`);
    for (const p of o.paths) {
      const m = /^steps\[(\d+)\]/.exec(p);
      assert.ok(m && divergent.includes(Number(m[1])), `${id} diff path ${p} outside divergent steps ${divergent}`);
    }
  }
});
