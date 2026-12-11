// L9b S2 parity replay + Group D direct asserts (case 33, proposed S-L9b-4).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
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
      // Group D (proposed S-L9b-4): §5.32 row 2 gives seq no output CmdLimit.
      // The whole output is built, then Fail::Output ends the exec with the
      // generic pipeline text, where the reference prints its per-command
      // "bash: seq: output size limit exceeded (25 bytes)". Divergent steps:
      // 0 and 2 (stderr text only; stdout, status 126 and limitName match).
      "l9b-s2/33-seq-outputcap": "S-L9b-4",
    },
  },
  reportPath: path("../../tmp/parity-report-l9b-s2.json"),
});

test("l9b-s2/33-seq-outputcap (Group D S-L9b-4): Fail::Output text, step 1 strict", async () => {
  const c = JSON.parse(readFileSync(path("../cases/l9b-s2/33-seq-outputcap.case.json"), "utf8"));
  const snap = JSON.parse(readFileSync(path("../cases/l9b-s2/33-seq-outputcap.snap.json"), "utf8"));
  const bash = new Bash({
    executionLimitProfile: "contain",
    executionLimits: c.engine.executionLimits,
    cwd: c.cwd,
  });
  const limitText = "bash: pipeline: total output size exceeded (>25 bytes), increase executionLimits.maxOutputSize\n";
  // Step 1 is unaffected: assert snapshot equality for it (section 2.4 item 5).
  const expected = [
    ["", limitText, 126],
    [snap.steps[1].stdout, snap.steps[1].stderr, snap.steps[1].exitCode],
    ["pre\n", limitText, 126],
  ];
  for (let i = 0; i < c.steps.length; i++) {
    const r = await bash.exec(c.steps[i].script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], expected[i], `step ${i}: ${c.steps[i].script}`);
  }
});
