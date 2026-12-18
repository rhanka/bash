# Feature: L6b-3 S2 shell help

## Objective
Register help and reproduce the ordered topic, pattern, option and path behavior of just-bash 3.6.0.

## Scope / Guardrails
- Work in tmp/plan-b2 on feat/l6b3-s2. Use make commit with hooks.
- English only, zero Python and no dependencies. Use the existing B6 topic index.
- Stop at +7700 gzip core bytes. Split before 950 changed lines outside test/cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/help.rs`
  - `kernel/src/fiber/vm.rs` (help dispatch only)
  - `kernel/tests/l6b3-s2.rs`
  - `test/l6b3-s2.test.mjs`
  - `test/parity/l6b3-s2.test.mjs`
  - `test/registry/l6b3-s2.json`
  - `test/cases/l6b3-s2/**` (preserve the five imported pairs and add explicit-path regression cases)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - All unlisted paths including budgets, specs, exclusions and other slices.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Round 1 B1 covers the grouped listing for bare /bin/help and /usr/bin/help, usage flags and output limits.
- Report size, replay failures and outstanding decisions to the conductor.

## Plan / Todo (lot-based)
- [x] Establish baseline measurements and import recorded cases.
- [x] Implement help, register the command and connect restricted shell dispatch.
- [x] Verify native suites, parity, limits, registry and paired core sizes.
- [ ] Remove branch scope before integration by the conductor.
