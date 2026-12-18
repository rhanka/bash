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
  - The hosted timing and live benchmark verdict remain unverified.
