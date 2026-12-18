import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";

// Each batch needs three concurrent children. No suite may start until
// all three build checks finish, including when one of them fails.
async function exercise(fail) {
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
        echo "rust ready" >&2
        for ((i=0; i<200; i++)); do
          [[ -e streamed ]] && break
          sleep 0.01
        done
        [[ -e streamed ]]
        touch rust.done ;;
      "node tools/run-tests.mjs node 2/2")
        if [[ $FAIL == yes ]]; then kill -TERM "$$"; fi ;;
    esac
  `, { mode: 0o755 });
  const child = spawn("bash", [join(repoRoot, "tools", "ci-check.sh")], {
    cwd, timeout: 10_000,
    env: { ...process.env, PATH: cwd + ":" + process.env.PATH, FAIL: fail },
  });
  let log = "", errors = "", streamed = false;
  child.stderr.setEncoding("utf8").on("data", (chunk) => { errors += chunk; });
  child.stdout.setEncoding("utf8").on("data", (chunk) => {
    log += chunk;
    // The Rust stub cannot finish until its stderr reaches the parent.
    if (!streamed && log.includes("[rust-tests] rust ready\n")) {
      streamed = true;
      writeFileSync(join(cwd, "streamed"), "");
    }
  });
  const [status] = await once(child, "close");
  assert.equal(status, fail === "yes" ? 1 : 0, log + errors);
  assert.equal(log.match(/^\[[\w-]+\] exit \d+$/gm)?.length, 6, log);
  const commands = [...log.matchAll(/^\[([\w-]+)\] ((?:make|node) .+)$/gm)];
  assert.equal(commands.length, 6, log);
  assert.deepEqual(Object.fromEntries(commands.map(([, name, command]) => [name, command])), {
    "size-gate": "make size-prebuilt",
    parity: "node tools/run-tests.mjs parity",
    "node-1": "node tools/run-tests.mjs node 1/2",
    "node-2": "node tools/run-tests.mjs node 2/2",
    gates: "node tools/check.mjs --gates",
    "rust-tests": "node tools/check.mjs --rust",
  });
  return log;
}

test("build checks finish before the two Node shards and parity run in parallel", async () => {
  assert.doesNotMatch(await exercise("no"), /::error::/);
});

test("parallel checks collect both a nonzero exit and a signal and wait for later checks", async () => {
  const log = await exercise("yes");
  assert.match(log, /::error::size-gate failed with exit 23/);
  assert.match(log, /::error::node-2 failed with exit 143/);
});
