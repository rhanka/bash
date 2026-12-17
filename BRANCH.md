# Feature — L9c S4 tree

## Objective
Implement the standard tree command and replay the four L4 oracle groups.

## Scope / Guardrails
- Work in tmp/plan-l4 on feat/l9c-s4, with commits in its lane clone.
- Use make commit and the repository hook. English text, zero Python.
- Stop at +2750 gzip core bytes. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/tree.rs`
  - `kernel/tests/l9c-s4.rs`
  - `test/l9c-s4.test.mjs`
  - `test/parity/l9c-s4.test.mjs`
  - `test/registry/l9c-s4.json`
  - `test/cases/l9c-s4/**` (unchanged import from origin/spec/remaining only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `spec/**`, shared infrastructure and all unlisted files
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Declare BRL4-EXn with reason, impact and rollback before any exception.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and verify the pinned cases.
- [ ] Implement bounded display-order traversal, flags and counters.
- [ ] Run release tests, registry and parity checks and paired size measurements.
- [ ] Remove this scope file before integration.
