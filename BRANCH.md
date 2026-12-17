# Fix — L9c S4 tree review, PR 228

## Objective
Match just-bash 3.6.0 for child ordering and symbolic link operands in L4.

## Scope / Guardrails
- Work in tmp/plan-l4 on feat/l9c-s4 and commit in tmp/lane-clone.
- Use make commit with the repository hook. English text, zero Python.
- Preserve traversal budgets and report gzip growth to the conductor.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/tree.rs`
  - `test/l9c-s4.test.mjs`
  - `test/cases/l9c-s4/**` for new black-box review regressions
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, shared infrastructure and all unlisted paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Record BRL4-EXn with reason, impact and rollback before any exception.

## Feedback Loop
The owner authorizes additional oracle recordings for the two review findings.

## Plan / Todo (lot-based)
- [ ] Record and replay filename order and root link regressions.
- [ ] Verify release tests, build, parity, size and panic counts.
- [ ] Remove this scope file before integration.
