# Fix: L15b-1 S6 (Y6) document I/O for yq

## Objective
Acquire input, isolate front matter, bridge the jq JSON codec and stage complete file edits.
Exercise cases 11-edit, 12-json and 90-yq-flags before Y7 registers the command.

## Scope / Guardrails
- Work in tmp/plan-y6 on feat/l15b1-s6 using a local clone and make commit.
- English text, no attribution trailers, zero Python, no dependencies.
- Stop at zero shipped core growth. Keep production linkage for Y7.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_io.rs`
  - `kernel/tests/l15b1-s6.rs`
  - `test/l15b1-s6.test.mjs`
  - `test/parity/l15b1-s6.test.mjs`
  - `test/registry/l15b1-s6.json`
  - `test/cases/l15b1-s6/**` (existing pairs and review probes)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All files owned by other slices and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report ambiguities and size changes to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure the PR baseline and probe fence and JSON behavior with the authorized oracle.
- [ ] Fix review findings in the Y6 adapter and cover each with native regressions.
- [ ] Verify both release suites, the build, size, panic count and Node tests.
- [ ] Remove this scope document before integration.
