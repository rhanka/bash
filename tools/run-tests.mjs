#!/usr/bin/env node
// The single test runner: every test/**/*.test.mjs, recursively, so a subdirectory suite is never skipped.
// Used by `make test` and by tools/check.mjs. Usage: node tools/run-tests.mjs [node i/n | parity | gates]
import { join, sep } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { repoRoot, walk } from "./lib.mjs";

export function testFiles(root = repoRoot) {
  return walk(join(root, "test"), (p) => p.endsWith(".test.mjs")).sort();
}

// Partition after recursive discovery, including future nested suites. Node's
// native --test-shard balances a sorted file count, but a contiguous shard
// would put both Cargo-heavy memory suites together.
export function selectTests(root, suite, shard) {
  const files = testFiles(root);
  if (!suite && !shard) return files;
  const gates = join(root, "test", "gates.test.mjs");
  if (suite === "gates" && !shard) return files.filter((file) => file === gates);
  const parity = join(root, "test", "parity") + sep;
  if (suite === "parity" && !shard) return files.filter((file) => file.startsWith(parity));
  if (suite !== "node" || !/^[1-9]\d*\/[1-9]\d*$/.test(shard)) throw new Error("expected node i/n, parity or gates");
  const [index, count] = shard.split("/").map(Number);
  if (!Number.isSafeInteger(count) || index > count) throw new Error("invalid shard");
  return files.filter((file) => file !== gates && !file.startsWith(parity)).filter((_, i) => i % count === index - 1);
}

export function runTests(root = repoRoot, suite, shard) {
  const files = selectTests(root, suite, shard);
  if (files.length === 0) {
    console.error("run-tests: empty test selection under test/");
    return 1;
  }
  // The two shards and parity already run side by side with Cargo and G3.
  // Keep one worker per suite on the shared runner and Node's default locally.
  const args = suite ? ["--test-concurrency=1"] : [];
  console.log("run-tests:", suite ?? "all", shard ?? "", files.length, "files", ...args);
  return spawnSync("node", ["--test", ...args, ...files], { cwd: root, stdio: "inherit" }).status ?? 1;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  if (process.argv.length > 4) throw new Error("too many arguments");
  process.exit(runTests(repoRoot, ...process.argv.slice(2)));
}
