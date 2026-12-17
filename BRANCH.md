# Feature — L16d S5 recursive search

## Objective
Register rg and correct binary input selection and search statistics for review #275.

## Scope / Guardrails
- Work in tmp/plan-r5 using the local lane clone. Use make commit with the hook enabled.
- English text, clean-room implementation, zero Python and no new dependencies.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/rg.rs`
  - `kernel/tests/l16d-s5.rs`
  - `test/l16d-s5.test.mjs`
  - `test/parity/l16d-s5.test.mjs`
  - `test/registry/l16d-s5.json`
  - `test/cases/l16d-s5/*` (preserve 09 and 10, add review cases under BR16d-EX1)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including `kernel/src/cmd/parts/**`, `spec/**`, `size-budget.json`,
    `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `Dockerfile*`, `docker-compose*.yml`, generated bindings and other rows' tests.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR16d-EXn with reason, impact and rollback before any scope exception.

## Feedback Loop
- BR16d-EX1 allows additional R5 oracle cases for the three binary input findings.
  Only the S5 suite gains fixtures. Roll back by removing the added pair and its name check.
- Report size stops and oracle differences to the conductor.

## Plan / Todo (lot-based)
- [x] Import 09-roots and 10-zip and measure the original R5 implementation.
- [ ] Probe stdin, NUL offsets and suppressed-file counters against just-bash 3.6.0.
- [ ] Fix binary handling in the R5 command and add coverage for each finding.
- [ ] Run release library suites, build, replay parity and report the 14,600-byte size stop.
- [ ] Remove this scope file before merge.
