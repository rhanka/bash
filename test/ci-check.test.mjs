import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";

// Each batch needs three concurrent children. No suite may start until
// all three build checks finish, including when one of them fails.
function exercise(fail) {
  const cwd = scratch("ci-driver");
  writeFileSync(join(cwd, "nice"), `#!/bin/bash
    set -eu
    [[ $1 == -n && $2 == 19 ]]
    shift 2
    echo "$*"
    if [[ $2 == tools/run-tests.mjs ]]; then
      [[ -e size.done && -e rust.done && -e gates.done ]] || exit 42
      batch=suites
    else
      batch=builds
    fi
    touch "$batch.$$"
    for ((i=0; i<200; i++)); do
      children=("$batch".*)
      (( \${#children[@]} == 3 )) && break
      sleep 0.01
    done
    (( \${#children[@]} == 3 ))
    case "$*" in
      "make size-prebuilt")
        touch size.done
        if [[ $FAIL == yes ]]; then exit 23; fi ;;
      "node tools/check.mjs --gates") touch gates.done ;;
      "node tools/check.mjs --rust")
        echo "rust finished" >&2
        touch rust.done ;;
      "node tools/run-tests.mjs node 2/2")
        if [[ $FAIL == yes ]]; then kill -TERM "$$"; fi ;;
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

test("build checks finish before the two Node shards and parity run in parallel", () => {
  assert.doesNotMatch(exercise("no"), /::error::/);
});

test("parallel checks collect both a nonzero exit and a signal and wait for later checks", () => {
  const log = exercise("yes");
  assert.match(log, /::error::size-gate failed with exit 23/);
  assert.match(log, /::error::node-2 failed with exit 143/);
});
