import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { scratch } from "./helpers.mjs";
import { selectTests, testFiles } from "../tools/run-tests.mjs";

test("the runner finds tests in nested subdirectories", () => {
  const root = scratch("runner");
  mkdirSync(join(root, "test", "parity", "deep"), { recursive: true });
  for (const f of ["a.test.mjs", "parity/b.test.mjs", "parity/deep/c.test.mjs", "parity/helper.mjs"]) writeFileSync(join(root, "test", f), "");
  assert.deepEqual(
    testFiles(root).map((p) => relative(join(root, "test"), p)),
    ["a.test.mjs", "parity/b.test.mjs", "parity/deep/c.test.mjs"],
  );
});

test("node shards, gates and parity are disjoint and exhaust every discovered suite", () => {
  const root = scratch("runner");
  for (const dir of ["api", "parity/deep", "parity-other"]) mkdirSync(join(root, "test", dir), { recursive: true });
  for (const file of ["a", "gates", "api/b", "parity/c", "parity/deep/d", "parity-other/e"]) {
    writeFileSync(join(root, "test", file + ".test.mjs"), "");
  }
  const parity = selectTests(root, "parity");
  assert.deepEqual(parity.map((p) => relative(join(root, "test"), p)), ["parity/c.test.mjs", "parity/deep/d.test.mjs"]);
  const shards = ["1/2", "2/2"].flatMap((part) => selectTests(root, "node", part));
  const gates = selectTests(root, "gates");
  assert.deepEqual(gates, [join(root, "test", "gates.test.mjs")]);
  assert.deepEqual([...shards, ...parity, ...gates].sort(), testFiles(root));
  assert.deepEqual(selectTests(root), testFiles(root));
  for (const args of [["node"], ["node", "0/2"], ["node", "3/2"], ["parity", "1/2"], ["other"]]) {
    assert.throws(() => selectTests(root, ...args));
  }
});
