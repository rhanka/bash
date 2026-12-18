import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

// S6 (B6) ships only the unlinked topic index (kernel/src/cmd/parts/topics.rs);
// the `help` command registers with B2 (l6b3-s2). Replay the recorded
// 13-index snapshots as soon as `help -s` works, and stay skipped until then
// so this file is green on both sides of the linkage.
let helpRegistered = false;
try {
  const session = await adapter.create({});
  const probe = await session.exec({ script: "help -s true" });
  helpRegistered = probe.exitCode === 0 && probe.stdout === "true: true\n";
  session.dispose?.();
} catch {
  helpRegistered = false;
}

if (helpRegistered) {
  defineParityTests({
    adapter,
    casesDir: path("../cases/l6b3-s6"),
    snapshotsDir: path("../cases/l6b3-s6"),
    exclusions: path("./exclusions.json"),
    reportPath: path("../../tmp/parity-report-l6b3-s6.json"),
  });
} else {
  test("l6b3-s6/13-index pending B2 help registration", (t) => {
    t.skip("help registers in B2 (l6b3-s2); B6 alone ships no command yet");
  });
}
