// Lot BC-2r exit checks that need no build: the pinned eligible hand A set is the 40 `ok` and
// `err` cases of stage A with every `unsupported` case excluded (5.2 step 2, 3.7), and the KR
// reading holds exactly at its allowance (5.3).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadSet } from "../tools/case.mjs";
import { eligibleA, krReading } from "../tools/retention-control.mjs";

const corpus = (f) => loadSet(fileURLToPath(new URL(`../corpus/hand/${f}`, import.meta.url)));
const pin = JSON.parse(readFileSync(fileURLToPath(new URL("../corpus/eligible-a.json", import.meta.url)), "utf8"));

test("the eligible hand A set is pinned: 40 cases, 30 ok and 10 err, no unsupported", () => {
  const cases = eligibleA(corpus("a.jsonl"));
  assert.equal(cases.length, 40);
  assert.equal(cases.filter((c) => c.class === "ok").length, 30);
  assert.equal(cases.filter((c) => c.class === "err").length, 10);
  assert.ok(cases.every((c) => c.class !== "unsupported"));
  assert.equal(pin.count, 40);
  assert.deepEqual(pin.ids, cases.map((c) => c.id));
  const rejected = corpus("unsupported.jsonl").filter((c) => c.stage === "A");
  assert.equal(rejected.length, 16);
  assert.ok(rejected.every((c) => !pin.ids.includes(c.id)), "no unsupported id is pinned");
});

test("KR holds at the allowance and fails above it, in both directions", () => {
  assert.deepEqual(krReading({ k0: 10000, k0u: 5000, k0r: 5100 }), { delta: 100, allowance: 100, holds: true });
  assert.equal(krReading({ k0: 10000, k0u: 5000, k0r: 5101 }).holds, false);
  assert.equal(krReading({ k0: 10000, k0u: 5000, k0r: 4900 }).holds, true);
  assert.equal(krReading({ k0: 10000, k0u: 5000, k0r: 4899 }).holds, false);
});
