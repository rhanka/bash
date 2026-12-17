# Feature — L16d S5 recursive search

## Objective
Register rg and correct multiline search statistics for review #275.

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
  - `test/cases/l16d-s5/*` (preserve 09, 10 and 18, add review cases under BR16d-EX2)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including `kernel/src/cmd/parts/**`, `spec/**`, `size-budget.json`,
    `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `Dockerfile*`, `docker-compose*.yml`, generated bindings and other rows' tests.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR16d-EXn with reason, impact and rollback before any scope exception.

## Feedback Loop
- BR16d-EX2 allows an additional R5 oracle case for the round-two counter finding.
  Only S5 gains fixtures. Roll back by removing the pair and its name check.
- Report size stops and oracle differences to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm the R5 implementation, prior review fixes and allowed paths.
- [ ] Probe multiline statistics, JSON events and count modes against just-bash 3.6.0.
- [ ] Fix R5 counter selection and add regression coverage.
- [ ] Run both release library suites, build, replay parity and measure size rules.
- [ ] Remove this scope file before merge.
