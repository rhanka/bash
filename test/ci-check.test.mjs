import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";

// Check the exact command under timeout, then run a stub with the real deadline.
async function exercise(fail) {
  const cwd = scratch("ci-driver");
  writeFileSync(join(cwd, "timeout"), `#!/bin/bash
    set -eu
    [[ $1 == --verbose && $2 == --kill-after=30s && $3 == 12m ]]
    limit=$3
    if [[ $FAIL == timeout && $* == *"make size-prebuilt" ]]; then limit=1s; fi
    exec /usr/bin/timeout "$1" "$2" "$limit" ./check "\${@:4}"
  `, { mode: 0o755 });
  writeFileSync(join(cwd, "check"), `#!/bin/bash
    set -eu
    echo "$*"
    if [[ $1 == nice ]]; then
      batch=builds
      count=4
      shift 3
    else
      batch=suites
      count=3
    fi
    touch "$batch.$$"
    for ((i=0; i<200; i++)); do
      children=("$batch".*)
      (( \${#children[@]} == count )) && break
      sleep 0.01
    done
    (( \${#children[@]} == count ))
    case "$*" in
      "make size-prebuilt")
        if [[ $FAIL == timeout ]]; then exec sleep 5; fi
        if [[ $FAIL == yes ]]; then exit 23; fi ;;
      "node tools/run-tests.mjs memory")
        if [[ $FAIL == memory ]]; then exit 101; fi ;;
      "node tools/check.mjs --rust")
        echo "rust ready" >&2
        for ((i=0; i<200; i++)); do
          [[ -e streamed ]] && break
          sleep 0.01
        done
        [[ -e streamed ]] ;;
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
  assert.equal(status, fail === "no" ? 0 : 1, log + errors);
  assert.equal(log.match(/^\[[\w-]+\] exit \d+$/gm)?.length, 7, log);
  const firstSuite = log.search(/^Starting (?:parity|node-)/m);
  assert.ok(firstSuite > 0, log);
  for (const name of ["size-gate", "gates", "rust-tests", "memory"]) {
    assert.ok(log.slice(0, firstSuite).includes(`[${name}] exit `), log);
  }
  const commands = [...log.matchAll(/^\[([\w-]+)\] ((?:nice|node|make) .+)$/gm)];
  assert.equal(commands.length, 7, log);
  assert.deepEqual(Object.fromEntries(commands.map(([, name, command]) => [name, command])), {
    "size-gate": "nice -n 19 make size-prebuilt",
    memory: "nice -n 19 node tools/run-tests.mjs memory",
    parity: "node tools/run-tests.mjs parity",
    "node-1": "node tools/run-tests.mjs node 1/2",
    "node-2": "node tools/run-tests.mjs node 2/2",
    gates: "nice -n 19 node tools/check.mjs --gates",
    "rust-tests": "nice -n 19 node tools/check.mjs --rust",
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

test("a memory failure fails the job even when all timed suites pass", async () => {
  const log = await exercise("memory");
  assert.match(log, /::error::memory failed with exit 101/);
  assert.equal(log.match(/::error::/g)?.length, 1, log);
});

test("a check timeout fails the job even when the next batch succeeds", async () => {
  const log = await exercise("timeout");
  assert.match(log, /::error::size-gate failed with exit 124/);
  assert.equal(log.match(/::error::/g)?.length, 1, log);
});

test("both workflows bound every job", () => {
  for (const file of ["check.yml", "bench.yml"]) {
    const yaml = readFileSync(join(repoRoot, ".github/workflows", file), "utf8");
    const jobs = yaml.split("\njobs:\n")[1].split(/^  [\w-]+:\n/m).slice(1);
    assert.equal(jobs.length, file === "check.yml" ? 2 : 1);
    for (const job of jobs) assert.match(job, /^    timeout-minutes: [1-9]\d*$/m);
  }
});
