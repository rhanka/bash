#!/usr/bin/env bash
# Run after the base and candidate builds. Each check reads the same dist/.
set -euo pipefail

pids=()
start_check() {
  local name=$1
  shift
  echo "Starting $name"
  # Wait on a subshell so pipefail covers both the check and the log filter.
  (
    status=0
    # Bound the whole process group, including Cargo and Node workers.
    timeout --verbose --kill-after=30s 12m "$@" 2>&1 |
      sed -u "s/^/[$name] /" || status=$?
    echo "[$name] exit $status"
    if (( status != 0 )); then
      echo "::error::$name failed with exit $status"
    fi
    exit "$status"
  ) &
  pids+=("$!")
}

# Collect every status and keep failures across batches.
failed=0
wait_for_checks() {
  local pid
  for pid in "${pids[@]}"; do
    wait "$pid" || failed=1
  done
  pids=()
}

# Both memory tests also invoke Cargo. Finish all builds before timed suites.
start_check size-gate nice -n 19 make size-prebuilt
start_check gates nice -n 19 node tools/check.mjs --gates
start_check rust-tests nice -n 19 node tools/check.mjs --rust
start_check memory nice -n 19 node tools/run-tests.mjs memory
wait_for_checks

# Match main's priority and three concurrent test files on the four-core runner.
start_check parity node tools/run-tests.mjs parity
start_check node-1 node tools/run-tests.mjs node 1/2
start_check node-2 node tools/run-tests.mjs node 2/2
wait_for_checks
exit "$failed"
