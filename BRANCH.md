# Feature L9c S1 (L1) — od

## Objective
Implement the standard od command against the five pinned L9c S1 case groups.

## Scope / Guardrails
- Work in tmp/plan-l1 on feat/l9c-s1. Commit via make commit with the hook enabled.
- Use budgeted kernel helpers, resumable work and no new dependencies.
- Stop for review at 1800 additional gzip core bytes. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary scope only)
  - `kernel/src/cmd/od.rs`
  - `kernel/tests/l9c-s1.rs`
  - `test/l9c-s1.test.mjs`
  - `test/parity/l9c-s1.test.mjs`
  - `test/registry/l9c-s1.json`
  - `test/cases/l9c-s1/**` (unchanged import from origin/spec/remaining only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All unlisted paths, including shared registry, other slices, judges and exclusions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
Report limits, differences and measured size to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and import the five oracle pairs unchanged.
- [ ] Register od and implement byte rendering and input handling.
- [ ] Verify release tests, WASM parity, limits, registry and size.
- [ ] Remove this scope file before integration.
