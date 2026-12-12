// The replay classification of 3.7: the committed cases of `l2` to `l5` and the 120 frozen ids, read
// against the expectation committed with each case — the snapshot the parity oracle recorded, never a
// fresh run of today's core — on `cur` and, when one is built, on a feature build of 4.2 through the
// internal kernel option (the mechanism of `test/kt.mjs`).
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { classify, frozen, replayIds, tally } from "../tools/frozen.mjs";
import { kernelOf, runCase } from "../tools/run.mjs";

const KERNEL_TEST = fileURLToPath(new URL("../../../dist/test/js/kernel-test/kernel-test.core.wasm", import.meta.url));
const STATUSES = ["pass", "fail", "unsupported", "defect"];

test("the committed cases of l2 to l5 classify against their committed expectation", async () => {
  const results = await classify({});
  assert.ok(results.length >= 200, `${results.length} cases`);
  const counts = tally(results);
  assert.equal(counts.divergent, undefined, JSON.stringify(results.filter((r) => r.status === "divergent"), null, 1));
  // `cur` never ends an exec with the contract of 3.6, so it never classifies as `unsupported`.
  assert.equal(counts.unsupported, undefined, "cur rejects a construct of the corpus");
  // A snapshot comparison that never bites would pass everything: cur diverges from bash where the
  // divergence rows of `test/parity` say it does, and that is what a committed expectation shows.
  assert.ok(counts.pass >= 150, `${counts.pass} pass of ${results.length}`);
  assert.ok(counts.fail >= 20, `${counts.fail} fail of ${results.length}`);
  for (const r of results.filter((x) => x.status === "fail")) assert.match(r.reason, /^(steps|fs|coverage|trace)\[/, r.id);
  // A case the harness cannot even create stops the same way on both sides and is no build reading.
  for (const r of results.filter((x) => x.status === "defect")) assert.match(r.reason, /^(step -1: |engine-defect at step )/, r.id);
});

test("a case whose committed expectation is bash's output fails, one that matches passes", async () => {
  const by = new Map((await classify({ ids: ["l2/command-word-nosplit", "l5/68a-div-case-quoting"] })).map((r) => [r.id, r]));
  assert.equal(by.get("l2/command-word-nosplit").status, "pass");
  // V24: the snapshot holds bash's `mixed`, cur prints `no-mixed`. A fresh `cur` run compared with
  // itself would hide it.
  const v24 = by.get("l5/68a-div-case-quoting");
  assert.equal(v24.status, "fail");
  assert.match(v24.reason, /^steps\[0\]\.stdout: first difference/);
});

test("the frozen replay set of 3.7 loads its ids once lot BC-0 has committed them", async (t) => {
  assert.equal(replayIds(fileURLToPath(new URL("../corpus/absent.txt", import.meta.url))), null);
  const ids = replayIds();
  if (ids === null) return t.skip("proto/bc/corpus/replay.txt is committed by lot BC-0");
  assert.equal(ids.length, 120);
  const set = await frozen();
  assert.deepEqual(set.missing, []);
  assert.equal(set.results.length, 120);
  assert.deepEqual(set.results.filter((r) => !STATUSES.includes(r.status)), []);
});

test("a feature build loads through the internal kernel option and is classified like any build", async (t) => {
  if (!existsSync(KERNEL_TEST)) return t.skip("dist/test/js/kernel-test is not built");
  const kernel = await kernelOf(KERNEL_TEST);
  assert.equal(typeof kernel.instantiate, "function");
  const r = await runCase({ stage: "A", class: "ok", script: "echo hi > f; cat f" }, { kernel });
  assert.deepEqual(r, { out: "hi\n", err: "", exit: 0, host: null, vfs: { "/home/user/f": { k: "file", b: "hi\n" } } });
  const results = await classify({ ids: ["l2/command-word-nosplit", "l3/comments-and-continuations"], kernel });
  assert.equal(results.length, 2);
  for (const x of results) assert.ok(STATUSES.includes(x.status), `${x.id}: ${x.status}`);
});
