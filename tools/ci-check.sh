#!/usr/bin/env bash
# Run after the base and candidate builds. Each check reads the same dist/.
set -euo pipefail
mkdir -p tmp
logs=$(mktemp -d tmp/ci-check.XXXXXXXX)
trap 'rm -rf "$logs"' EXIT

names=()
pids=()
start_check() {
  local name=$1
  shift
  echo "Starting $name"
  nice -n 19 "$@" >"$logs/$name" 2>&1 &
  pids+=("$!")
  names+=("$name")
}

# Collect every status and keep failures across batches.
failed=0
wait_for_checks() {
  local i name status
  for i in "${!pids[@]}"; do
    name=${names[i]}
    status=0
    wait "${pids[i]}" || status=$?
    echo "::group::$name (exit $status)"
    cat "$logs/$name" || failed=1
    printf '\n::endgroup::\n'
    if (( status != 0 )); then
      echo "::error::$name failed with exit $status"
      failed=1
    fi
  done
  pids=()
  names=()
}

# The native tests, named build and G3 rebuilds compete for all four CPUs.
start_check size-gate make size-prebuilt
start_check gates node tools/check.mjs --gates
start_check rust-tests node tools/check.mjs --rust
wait_for_checks

# Match main's three concurrent test files on the four-core runner.
start_check parity node tools/run-tests.mjs parity
start_check node-1 node tools/run-tests.mjs node 1/2
start_check node-2 node tools/run-tests.mjs node 2/2
wait_for_checks
exit "$failed"
