# Fix: Merge-train 3 predicate compatibility

## Objective
Restore the file-predicate and bracket exit statuses pinned by main while
preserving PR #130's test and bracket parity wherever the contracts agree.

## Scope / Guardrails
- Work in `tmp/train3`. Commit in its lane clone, using the local hooks.
- Use release builds and shared Cargo targets. Keep CI's existing assertions.
- Keep source, commits, and documentation in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/{test_builtin,test_tests,tests,vm}.rs`
  - `test/cases/l6b1/test-bracket-invalid-integer.*.json`
  - `test/parity/{l6b1-s1,train3-fix}.test.mjs`
  - `test/parity/exclusions.json`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`, `.track/**`
- **Conditional Paths (allowed only with explicit exception)**:
  - None.
- **Exception process**:
  - Declare a `BRxx-EXn` in the feedback loop with reason, impact, and rollback.

## Feedback Loop
Record agent blockers and owner decisions here.

## Plan / Todo (lot-based)
- Confirm the train head and reproduce the L4 failures.
- Restore pinned predicate behavior and replay the L6b-1 reference cases.
- Build, test, measure size, and verify the fast-forward bundle.
