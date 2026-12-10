// L9b S2 parity replay + Group D direct asserts (case 33, proposed S-L9b-4;
// case 22, proposed P-L9b-18/P-L9b-19).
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
      // Group D (proposed P-L9b-18, P-L9b-19): step 4, printf -v on an array
      // name — the reference reads $a as the new scalar while ${a[0]} keeps
      // its element; the kernel scalar read prefers element 0. Step 5,
      // printf -v on a nameref — the reference writes through to the target
      // ($r and $target both newval) and `declare -p r` prints the nameref;
      // the kernel sets the nameref entry itself with no chase in the
      // command (section 5.11), so $r reads empty, $target keeps its value,
      // and `declare -p r` prints nothing. Divergent steps: 4 and 5.
      "l9b-s2/22-printf-v-scope": "P-L9b-18, P-L9b-19",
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

test("l9b-s2/22-printf-v-scope (Group D P-L9b-18, P-L9b-19): steps 0-3 strict, 4-5 kernel", async () => {
  const c = JSON.parse(readFileSync(path("../cases/l9b-s2/22-printf-v-scope.case.json"), "utf8"));
  const snap = JSON.parse(readFileSync(path("../cases/l9b-s2/22-printf-v-scope.snap.json"), "utf8"));
  const flags = [];
  const bash = new Bash({
    cwd: c.cwd,
    coverage: { hit: (f) => { if (f.startsWith("cmd:flag:")) flags.push(f); } },
  });
  // Steps 0-3 are unaffected: assert snapshot equality for them
  // (section 2.4 item 5). Steps 4-5 assert the kernel values exactly.
  const kernelSteps = {
    4: ["[one][one][two]", "", 0],
    5: ["[][old]", "", 0],
  };
  for (let i = 0; i < c.steps.length; i++) {
    const step = c.steps[i];
    const r = await bash.exec(step.script, step.stdin !== undefined ? { stdin: step.stdin } : {});
    const expected = kernelSteps[i] ?? [snap.steps[i].stdout, snap.steps[i].stderr, snap.steps[i].exitCode];
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], expected, `step ${i}: ${step.script}`);
  }
  assert.deepEqual(flags, [
    "cmd:flag:printf:-v", "cmd:flag:printf:-v", "cmd:flag:printf:-v",
    "cmd:flag:printf:-v", "cmd:flag:printf:-v", "cmd:flag:printf:-v",
  ]);
  // The snapshot's final fs is empty and no step writes a file.
  assert.deepEqual(snap.fs, {});
  assert.deepEqual(await bash.fs.readdir("/home/user"), []);
});
