# Feature — L15b-1 S4 (Y4) YAML writer

## Objective
Render YAML from the shared jq arena with bounded work and staged output.

## Scope / Guardrails
- Work in tmp/plan-y4 on feat/l15b1-s4. Use make commit with the repository hook.
- English text, zero Python and zero new dependencies. No shipped growth before Y7.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/y_emit.rs`
  - `test/cases/l15b1-s4/**` (unchanged oracle pairs only)
  - `test/l15b1-s4.test.mjs`
  - `test/parity/l15b1-s4.test.mjs`
  - `kernel/tests/l15b1-s4.rs`
  - `test/registry/l15b1-s4.json`
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `spec/**`, exclusions, generated bindings and all other rows
- **Conditional Paths (allowed only with explicit exception)**
  - All remaining paths
- **Exception process**
  - Record BRxx-EXn with reason, impact and rollback before changing scope.

## Feedback Loop
- Report divergences or budget issues to the conductor for owner review.

## Plan / Todo (lot-based)
- [ ] Measure the origin/main baseline and import 07 and 08.
- [ ] Implement resumable block rendering, quoting and literal strings.
- [ ] Verify release tests, snapshots, limits and paired size. Remove scope before integration.
