import assert from "node:assert/strict";
import { test } from "node:test";
import { measure } from "./perf-relative.mjs";

test("measure rejects when the attempt budget is exhausted with 12 clean pairs", async (t) => {
  let now = 0;
  let runs = 0;
  t.mock.method(performance, "now", () => now++);
  const bash = {
    async exec(script) {
      assert.equal(script, "subject");
      // After three warm-ups and twelve clean pairs, one of every four subject blocks stalls.
      if (runs >= 3 + 12 * 4 && (runs - 3) % 4 === 0) now += 10;
      runs++;
      return { exitCode: 0, stderr: "", stdout: "ok" };
    },
  };

  await assert.rejects(measure(bash, "subject", "ok"), /only 12\/13 pairs were clean after 40 attempts/);
  assert.equal(runs, 3 + 40 * 4);
});
