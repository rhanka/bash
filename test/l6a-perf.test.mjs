import assert from "node:assert/strict";
import { performance } from "node:perf_hooks";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

const cases = [
  ["function-local unset", "f(){ local x=1; unset x; }; for ((i=0;i<1000;i++)); do f; done", 20],
  ["declaration listing", "for ((i=0;i<500;i++)); do export x=val; declare -p x >/dev/null; done", 20],
  ["builtin resolution", "for ((i=0;i<1000;i++)); do command -v echo >/dev/null; builtin true; done", 20],
  ["read loop", "while IFS=: read -r a b c; do :; done </lines", 30],
  ["mapfile", "mapfile -t arr </long; echo \"${#arr[@]}\"", 25],
  ["executable script", "for ((i=0;i<200;i++)); do worker; done", 40],
];

for (const [name, script, cap] of cases) {
  // V37 defers the `declare -p` listing to L6a-1b, so the gate keeps the spec script but cannot run it yet.
  const skip = name === "declaration listing" ? "V37: declare -p listings are deferred to L6a-1b" : false;
  // Owner rule 12/12: timing gates live in the bench job as ratios to just-bash 3.6.0 on the same
  // runner. The check job only reports the median against the spec reference cap.
  test(`L6a median runtime for ${name} is reported against ${cap} ms`, { skip }, async (t) => {
    const bash = new Bash({ env: { PATH: "/bin:/usr/bin" }, executionLimitProfile: "normal", files: {
      "/lines": "alpha:beta:gamma-delta-epsilon\n".repeat(2_000),
      "/long": "abcdefghijklmnopqrs\n".repeat(10_000),
      "/bin/worker": { content: "#!/virtual\n:", mode: 493 },
    } });
    const times = [];
    for (let i = 0; i < 8; i++) {
      const start = performance.now();
      const r = await bash.exec(script);
      const elapsed = performance.now() - start;
      assert.equal(r.exitCode, 0, r.stderr);
      assert.equal(r.stderr, "");
      if (i >= 3) times.push(elapsed);
    }
    times.sort((a, b) => a - b);
    t.diagnostic(`${name}: ${times[2].toFixed(2)} ms (reference cap ${cap} ms, ${times[2] <= cap ? "within" : "over"})`);
  });
}
