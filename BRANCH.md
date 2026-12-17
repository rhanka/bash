# Feature — L16d S5 recursive search

## Objective
Register rg and connect the existing parser, walker, matcher, decoder and output sinks.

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
  - `test/cases/l16d-s5/*` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including `kernel/src/cmd/parts/**`, `spec/**`, `size-budget.json`,
    `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `Dockerfile*`, `docker-compose*.yml`, generated bindings and other rows' tests.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR16d-EXn with reason, impact and rollback before any scope exception.

## Feedback Loop
- Report size stops and oracle differences to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and import 09-roots and 10-zip.
- [ ] Integrate L16d S5 within 950 lines and the 14600-byte gzip stop.
- [ ] Run release unit suites, build, registry checks, parity and size comparisons.
- [ ] Remove this scope file before merge.
