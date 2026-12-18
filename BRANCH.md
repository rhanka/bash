# CI speedup for shared runners

## Objective
Reduce the queue waits on the critical path of PR #311. Preserve every gate,
including unoptimized native stack checks, and both required check names.

## Scope / Guardrails
- Lot CI speedup in `tmp/ci-speedup`. Deliver a local bundle from the lane clone.
- Use the repository hooks and selective staging. No attribution trailers.
- Use Node and shell, pinned tools, local release builds and the shared targets.
- Restore Cargo's test profile in CI. Keep timing measurements on a quiet runner.
- No local benchmark series or full check. No push or PR.
- Lot 7 covers round two of PR #311. Keep all time limits and the full test partition.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/check.mjs`, `tools/run-tests.mjs`, `tools/gates.mjs`
  - `tools/check-attribution.sh`, `tools/ci-*.mjs`, `tools/ci-check.sh`
  - `test/runner.test.mjs`, `test/gates.test.mjs`, `test/ci-*.test.mjs`
  - `test/size-gate.test.mjs`, `test/sz-0b-bench.test.mjs` (workflow contracts only)
  - `.github/actions/**`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `bench/**`, `test/cases/**`, `test/parity/**`
  - `size-budget.json`, `.track/**`, `tools/size-gate.mjs`, `package.json`, `.githooks/**`
  - `LICENSE`, `Dockerfile*`, `docker-compose*.yml`
- **Conditional Paths (allowed only with explicit exception)**:
  - `.github/workflows/**`, `Makefile`
- **Exception process**:
  - Declare the reason, impact and rollback below before changing a protected path.

## Feedback Loop
- **BR01-EX1** covers `.github/workflows/check.yml` and `.github/workflows/bench.yml`.
  Queue delays require independent check and bench jobs. Each builds its own
  inputs and consumes them locally. Revert the workflow, action and contract
  changes together to restore the artifact handoff.
- **BR01-EX2** covers `Makefile` to consume prebuilt data in CI.
  Keep the local build prerequisite. Revert the split recipe with its CI caller.
- **BR01-EX3** covers both workflow files for job timeouts and the check schedule.
  Bound hung jobs and separate timed suites from concurrent verification builds.
  Roll back the workflow edits together with the driver and its contract tests.

## Plan / Todo (lot-based)
- [x] Lot 0 — Trace commands, scope and recent Actions logs.
- [x] Lot 1 — Batch history checks, partition tests, cache tools and build outputs.
- [x] Lot 2 — Evaluate sharing artifacts across jobs while preserving base judges.
- [x] Lot 3 — Validate YAML, graph, gates, release output and test coverage.
- [x] Lot 4 — Restore native stack coverage, verify G3 inputs and remove retired staging.
- [x] Lot 5 — Run checks concurrently with a shell driver and schedule bench independently.
  - Exercise the driver with failing child processes and verify each exit status.
- [x] Lot 6 — Verify coverage, failure handling, workflow syntax and release sizes.
  - All six commands passed locally. The two workflows queue check and bench independently.
  - The hosted run took 10m43s. Bench passed and five timing checks failed under load.
- [ ] Lot 7 — Resolve round-two findings on branch scope, scheduling and logs.
  - Check only changes introduced by the PR and preserve push comparisons.
  - Protect native stack checks from profile overrides. Bound and stream each check.
  - Validate the schedule, suite coverage, failure handling and release output locally.
  - Verify timing on two consecutive hosted runs after delivery.
- [ ] Lot 8 — Resolve round-three scheduling and integration findings for PR #311.
  - Merge main and retire both branch declarations at the scope conflict.
  - Limit changes to the CI driver, test selector and their contract tests.
  - Keep every bound and check. Run the release memory test before the Node
    suites, which inherit the runner's priority.
  - Verify failure propagation, coverage and two local runs of the driver.
