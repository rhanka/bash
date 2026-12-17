# Feature: yq format contract and option scanner

## Objective
Deliver L15b-1 S1 (Y1) on `feat/l15b1-s1`. Share the jq value arena and meter
between adapters and select input and output formats from yq arguments.

## Scope / Guardrails
- Work in `tmp/plan-y1` and its local lane clone. Commit via `make commit` with the hook active.
- Keep the helper test-only until registration. Stop at any shipped core growth.
- Zero Python, zero third-party dependencies, English text and no attribution trailers.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_format.rs`
  - `kernel/tests/l15b1-s1.rs`
  - `test/l15b1-s1.test.mjs`
  - `test/parity/l15b1-s1.test.mjs`
  - `test/registry/l15b1-s1.json`
  - `test/cases/l15b1-s1/*` (unchanged oracle pairs from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`, other rows and all unlisted paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback before a scope exception.

## Feedback Loop
- No scope exceptions. Y7 owns registration and full replay with the available adapters.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and verify 01-formats and 02-auto.
- [ ] Publish the contract, bounded argument scanner and native tests.
- [ ] Run release library tests in both configurations, parity checks and paired size checks.
- [ ] Hand off the bundle for CI and remove the scope file before integration.
