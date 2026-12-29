import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { repoRoot, scratch } from "./helpers.mjs";
import { selectTests, testFiles } from "../tools/run-tests.mjs";

test("both native runs use the unoptimized test profile for the 64 KiB stack checks", () => {
  const bin = scratch("cargo-args");
  writeFileSync(join(bin, "cargo"), `#!/bin/sh
    test -z "$CARGO_PROFILE_DEV_OPT_LEVEL$CARGO_PROFILE_TEST_OPT_LEVEL" || exit 1
    test -z "$CARGO_PROFILE_DEV_DEBUG$CARGO_PROFILE_TEST_DEBUG" || exit 1
    printf '%s\\n' "$*" >> "$RECORD"
  `, { mode: 0o755 });
  const record = join(bin, "args");
  execFileSync(process.execPath, ["tools/check.mjs", "--rust"], {
    cwd: repoRoot,
    env: {
      PATH: bin, RECORD: record,
      CARGO_PROFILE_DEV_OPT_LEVEL: "3", CARGO_PROFILE_TEST_OPT_LEVEL: "z",
      CARGO_PROFILE_DEV_DEBUG: "0", CARGO_PROFILE_TEST_DEBUG: "0",
    },
  });
  assert.deepEqual(readFileSync(record, "utf8").trim().split("\n"), [
    "test --workspace --locked --offline --quiet",
    "test --locked -p sentropic-bash-kernel --lib --features test-commands --offline --quiet",
  ]);
});

test("the memory suite, both shards and parity use one test worker each", () => {
  const bin = scratch("node-workers");
  writeFileSync(join(bin, "node"), `#!/bin/sh
    test "$1" = --test && test "$2" = --test-concurrency=1
  `, { mode: 0o755 });
  for (const args of [["node", "1/2"], ["node", "2/2"], ["parity"], ["memory"]]) {
    execFileSync(process.execPath, ["tools/run-tests.mjs", ...args], {
      cwd: repoRoot, env: { PATH: bin },
    });
  }
});

test("the full local run uses two test workers", () => {
  const bin = scratch("node-workers");
  writeFileSync(join(bin, "node"), `#!${process.execPath}
    const [mode, concurrency] = process.argv.slice(2);
    if (mode !== "--test" || concurrency !== "--test-concurrency=2") {
      console.error("Unexpected runner arguments:", mode, concurrency);
      process.exitCode = 1;
    }
  `, { mode: 0o755 });
  execFileSync(process.execPath, ["tools/run-tests.mjs"], {
    cwd: repoRoot, env: { PATH: bin },
  });
});

test("the runner finds tests in nested subdirectories", () => {
  const root = scratch("runner");
  mkdirSync(join(root, "test", "parity", "deep"), { recursive: true });
  for (const f of ["a.test.mjs", "parity/b.test.mjs", "parity/deep/c.test.mjs", "parity/helper.mjs"]) writeFileSync(join(root, "test", f), "");
  assert.deepEqual(
    testFiles(root).map((p) => relative(join(root, "test"), p)),
    ["a.test.mjs", "parity/b.test.mjs", "parity/deep/c.test.mjs"],
  );
});

test("node shards, gates, memory and parity partition all discovered tests", () => {
  const root = scratch("runner");
  for (const dir of ["api", "parity/deep", "parity-other"]) mkdirSync(join(root, "test", dir), { recursive: true });
  for (const file of ["a", "gates", "api/b", "parity/c", "parity/deep/d", "parity-other/e"]) {
    writeFileSync(join(root, "test", file + ".test.mjs"), "");
  }
  const memory = ["mem-allocator", "mem-native-perf"].map((name) => join(root, "test", name + ".test.mjs"));
  writeFileSync(memory[0], "");
  assert.throws(() => selectTests(root, "memory"), /missing memory test/);
  writeFileSync(memory[1], "");
  assert.deepEqual(selectTests(root, "memory"), memory);
  const parity = selectTests(root, "parity");
  assert.deepEqual(parity.map((p) => relative(join(root, "test"), p)), ["parity/c.test.mjs", "parity/deep/d.test.mjs"]);
  const shards = ["1/2", "2/2"].flatMap((part) => selectTests(root, "node", part));
  const gates = selectTests(root, "gates");
  assert.deepEqual(gates, [join(root, "test", "gates.test.mjs")]);
  assert.deepEqual([...shards, ...parity, ...gates, ...memory].sort(), testFiles(root));
  assert.deepEqual(selectTests(root), testFiles(root));
  for (const args of [["node"], ["node", "0/2"], ["node", "3/2"], ["parity", "1/2"], ["memory", "1/2"], ["other"]]) {
    assert.throws(() => selectTests(root, ...args));
  }
});

test("check and bench queue independently and check schedules each test file once", () => {
  const workflow = readFileSync(join(repoRoot, ".github", "workflows", "check.yml"), "utf8");
  const jobs = workflow.split("\njobs:\n")[1];
  assert.deepEqual(jobs.match(/^  [\w-]+:/gm), ["  check:", "  bench:"]);
  assert.doesNotMatch(jobs, /needs:|continue-on-error:|^    if:/m);
  assert.match(jobs.split("\n  bench:")[0], /actions\/wasm-build[\s\S]*run: bash tools\/ci-check\.sh/);
  const driver = readFileSync(join(repoRoot, "tools", "ci-check.sh"), "utf8");
  const parts = [...driver.matchAll(/^start_check \S+ node tools\/run-tests\.mjs node (\S+)$/gm)].map((m) => m[1]);
  assert.deepEqual(parts, ["1/2", "2/2"]);
  assert.match(driver, /tools\/run-tests\.mjs parity/);
  assert.match(driver, /tools\/check\.mjs --gates/);
  assert.deepEqual([
    ...parts.flatMap((part) => selectTests(repoRoot, "node", part)),
    ...selectTests(repoRoot, "parity"),
    ...selectTests(repoRoot, "gates"),
    ...selectTests(repoRoot, "memory"),
  ].sort(), testFiles());
});
