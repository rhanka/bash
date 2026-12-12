// The replay classification of 3.7: the committed cases of `l2` to `l5` and the 120 frozen ids,
// replayed on `cur` and, when one is built, on a feature build of 4.2 through the internal kernel
// option (the mechanism of `test/kt.mjs`).
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { classify, frozen, replayIds, tally } from "../tools/frozen.mjs";
import { kernelOf, runCase } from "../tools/run.mjs";

const KERNEL_TEST = fileURLToPath(new URL("../../../dist/test/js/kernel-test/kernel-test.core.wasm", import.meta.url));

test("the committed cases of l2 to l5 classify as themselves on cur", async () => {
  const results = await classify({});
  assert.ok(results.length >= 200, `${results.length} cases`);
  const counts = tally(results);
  assert.equal(counts.divergent, undefined, JSON.stringify(results.filter((r) => r.status === "divergent"), null, 1));
  assert.equal(counts.unsupported, undefined, "cur rejects a construct of the corpus");
  // A case the harness cannot even create stops the same way on both sides and is no build reading.
  for (const r of results.filter((x) => x.status === "defect")) assert.match(r.reason, /^step -1: /, r.id);
});

test("the frozen replay set of 3.7 loads its ids once lot BC-0 has committed them", async (t) => {
  assert.equal(replayIds(fileURLToPath(new URL("../corpus/absent.txt", import.meta.url))), null);
  const ids = replayIds();
  if (ids === null) return t.skip("proto/bc/corpus/replay.txt is committed by lot BC-0");
  assert.equal(ids.length, 120);
  const set = await frozen();
  assert.deepEqual(set.missing, []);
  assert.equal(set.results.length, 120);
  assert.deepEqual(set.results.filter((r) => r.status === "divergent"), []);
});

test("a feature build loads through the internal kernel option and is classified like any build", async (t) => {
  if (!existsSync(KERNEL_TEST)) return t.skip("dist/test/js/kernel-test is not built");
  const kernel = await kernelOf(KERNEL_TEST);
  assert.equal(typeof kernel.instantiate, "function");
  const r = await runCase({ stage: "A", class: "ok", script: "echo hi > f; cat f" }, { kernel });
  assert.deepEqual(r, { out: "hi\n", err: "", exit: 0, host: null, vfs: { "/home/user/f": { k: "file", b: "hi\n" } } });
  const results = await classify({ ids: ["l2/command-word-nosplit", "l3/comments-and-continuations"], kernel });
  assert.equal(results.length, 2);
  for (const x of results) assert.ok(["same", "divergent", "unsupported", "defect"].includes(x.status), x.id);
});
