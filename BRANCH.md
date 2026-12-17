# Feature — L16d S5 recursive search

## Objective
Register rg and fix multiline row formatting and filename overrides for review #275.

## Scope / Guardrails
- Work in tmp/plan-r5 using the local lane clone. Use make commit with the hook enabled.
- English text, clean-room implementation, zero Python and no new dependencies.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/rg.rs`
  - `kernel/src/cmd/parts/rg_args.rs` and `kernel/src/cmd/parts/rg_lines.rs` under BR16d-EX3
  - `kernel/tests/l16d-s5.rs`
  - `test/l16d-s5.test.mjs`
  - `test/parity/l16d-s5.test.mjs`
  - `test/registry/l16d-s5.json`
  - `test/cases/l16d-s5/*` (preserve existing cases and add round-three cases)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including the remaining shared modules, `spec/**`, `size-budget.json`,
    `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `Dockerfile*`, `docker-compose*.yml`, generated bindings and other rows' tests.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR16d-EXn with reason, impact and rollback before any scope exception.

## Feedback Loop
- BR16d-EX3 covers the two blocking findings in review #275 round three. The shared
  scanner owns short and long options. The shared line sink owns match prefixes
  and context windows. Keep their changes local to rg and add S5 oracle fixtures.
  Roll back each correction together with its case pair and case list entry.

## Plan / Todo (lot-based)
- [x] Check the R5 scope and review findings against the existing integration.
- [ ] Compare forced filename modes and multiline projections with just-bash 3.6.0.
- [ ] Correct both findings with regression coverage.
- [ ] Run both release library suites, build, replay parity and measure size rules.
- [ ] Remove this scope file before merge.
