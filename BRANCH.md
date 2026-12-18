# Feature: L6b-3 S4 status commands

## Objective
Register true and false for explicit paths and verify the six shell command stubs against just-bash 3.6.0.

## Scope / Guardrails
- Work in tmp/plan-b4 on feat/l6b3-s4. Use make commit with hooks in the local clone.
- English only, zero Python and no dependencies. Preserve the direct VM fast path.
- Stop at +650 gzip core bytes. Split before 950 changed lines outside test/cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/status.rs`
  - `kernel/tests/l6b3-s4.rs`
  - `test/l6b3-s4.test.mjs`
  - `test/parity/l6b3-s4.test.mjs`
  - `test/registry/l6b3-s4.json`
  - `test/cases/l6b3-s4/**` (unchanged from origin/spec/remaining)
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
- Report size, replay failures and outstanding decisions to the conductor.

## Plan / Todo (lot-based)
- [ ] Establish baseline measurements and import cases 08 and 09.
- [ ] Register true and false and verify filtered layout and explicit dispatch.
- [ ] Verify native suites, parity, limits, registry and paired core sizes.
- [ ] Remove branch scope before integration by the conductor.
