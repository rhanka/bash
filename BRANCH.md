# Feature: L9c S6 file classification

## Objective
Implement the standard file command from L9c §5.6 and replay the six S6 oracle pairs.

## Scope / Guardrails
- Work in tmp/plan-l6 via its local lane clone. Use make commit with repository hooks.
- Clean-room Rust, no dependencies, no Python. English text only.
- Split before 950 changed lines outside test/cases. Stop at 3100 added gzip core bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/file.rs`
  - `kernel/tests/l9c-s6.rs`
  - `test/l9c-s6.test.mjs`
  - `test/parity/l9c-s6.test.mjs`
  - `test/registry/l9c-s6.json`
  - `test/cases/l9c-s6/**` (unchanged import from origin/spec/remaining only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - Shared infrastructure, exclusions, other slices and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BR9c-EXn in Feedback Loop with rationale, impact and rollback before changing scope.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and import the pinned S6 pairs.
- [ ] Register file, classify paths and bytes, and exercise limits and suspension.
- [ ] Run both release library suites, build, registry and parity checks, and compare size.
- [ ] Hand off the bundle for integration and CI. Remove this scope file before merge.
