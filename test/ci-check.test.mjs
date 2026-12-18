import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";

// The first child waits for the last one to start. A serial driver times out.
function exercise(fail) {
  const cwd = scratch("ci-driver");
  writeFileSync(join(cwd, "nice"), `#!/bin/bash
    set -eu
    [[ $1 == -n && $2 == 19 ]]
    shift 2
    echo "$*"
    case "$*" in
      "make size-prebuilt")
        for ((i=0; i<200; i++)); do
          [[ -e rust-started ]] && break
          sleep 0.01
        done
        [[ -e rust-started ]]
        if [[ $FAIL == yes ]]; then exit 23; fi ;;
      "node tools/run-tests.mjs node 2/2")
        if [[ $FAIL == yes ]]; then kill -TERM "$$"; fi ;;
      "node tools/check.mjs --rust")
        touch rust-started
        sleep 0.05
        echo "rust finished" >&2 ;;
    esac
  `, { mode: 0o755 });
  const result = spawnSync("bash", [join(repoRoot, "tools", "ci-check.sh")], {
    cwd, encoding: "utf8", timeout: 10_000,
    env: { ...process.env, PATH: cwd + ":" + process.env.PATH, FAIL: fail },
  });
  assert.ifError(result.error);
  assert.equal(result.status, fail === "yes" ? 1 : 0, result.stdout + result.stderr);
  const groups = [...result.stdout.matchAll(/^::group::(\S+) \(exit (\d+)\)\n([\s\S]*?)^::endgroup::/gm)];
  assert.equal(groups.length, 6, result.stdout);
  const logs = Object.fromEntries(groups.map(([, name, , log]) => [name, log.trim()]));
  assert.deepEqual(logs, {
    "size-gate": "make size-prebuilt",
    parity: "node tools/run-tests.mjs parity",
    "node-1": "node tools/run-tests.mjs node 1/2",
    "node-2": "node tools/run-tests.mjs node 2/2",
    gates: "node tools/check.mjs --gates",
    "rust-tests": "node tools/check.mjs --rust\nrust finished",
  });
  return result.stdout;
}

test("parallel checks keep separate logs and pass when every command succeeds", () => {
  assert.doesNotMatch(exercise("no"), /::error::/);
});

test("parallel checks collect both a nonzero exit and a signal and wait for later checks", () => {
  const log = exercise("yes");
  assert.match(log, /::error::size-gate failed with exit 23/);
  assert.match(log, /::error::node-2 failed with exit 143/);
});
