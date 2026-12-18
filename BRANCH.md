# CI: Speed up the merge pipeline

## Objective
Reduce time to a merge verdict for ci/speedup. Preserve all checks, reproducibility
builds, size and performance judges, replay coverage and failure propagation.

## Scope / Guardrails
- Lot CI speedup in `tmp/ci-speedup`. Deliver a local bundle from the lane clone.
- Use the repository hooks and selective staging. No attribution trailers.
- Use Node and shell, pinned tools, release builds and the shared targets.
- No local benchmark series or full check. No push or PR.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/check.mjs`, `tools/run-tests.mjs`, `tools/gates.mjs`
  - `tools/check-attribution.sh`, `tools/ci-*.mjs`
  - `test/runner.test.mjs`, `test/gates.test.mjs`, `test/ci-*.test.mjs`
  - `test/size-gate.test.mjs`, `test/sz-0b-bench.test.mjs` (workflow contracts only)
  - `.github/actions/**`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `bench/**`, `test/cases/**`, `test/parity/**`
  - `size-budget.json`, `tools/size-gate.mjs`, `package.json`, `.githooks/**`
  - `LICENSE`, `Dockerfile*`, `docker-compose*.yml`
- **Conditional Paths (allowed only with explicit exception)**:
  - `.github/workflows/**`, `Makefile`
- **Exception process**:
  - Declare the reason, impact and rollback below before changing a protected path.

## Feedback Loop
- **BR01-EX1** covers `.github/workflows/check.yml` and `.github/workflows/bench.yml`.
  The requested split needs a shared build and explicit dependencies. This changes
  scheduling and artifact transport. Restore the original workflows and contract
  assertions together to roll back.
- **BR01-EX2** covers `Makefile` to consume prebuilt data in CI.
  Keep the local build prerequisite. Revert the split recipe with its CI caller.

## Plan / Todo (lot-based)
- [x] Lot 0 — Trace commands, scope and recent Actions logs.
- [x] Lot 1 — Batch history checks, partition tests, cache tools and build outputs.
- [x] Lot 2 — Share artifacts, preserve base judges and require all jobs.
- [x] Lot 3 — Validate YAML, graph, gates, release output and test coverage.
- [x] Handoff — Document measurements and remaining runner uncertainty in the lane report.
