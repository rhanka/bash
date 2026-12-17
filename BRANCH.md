# Fix file classification in L9c S6 (L6)

## Objective
Resolve the 13 blocking findings on PR #232 against just-bash 3.6.0.

## Scope / Guardrails
- Work in the plan-l6 lane clone on feat/l9c-s6.
- Use recorded black-box observations and bounded, metered kernel operations.
- Use English commits through make commit with the attribution hook enabled.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/file.rs`
  - `test/l9c-s6.test.mjs`
  - `test/parity/l9c-s6.test.mjs`
  - `test/cases/l9c-s6/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, shared kernels and unrelated tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/tests/l9c-s6.rs`, `test/registry/l9c-s6.json`
- **Exception process**:
  - Record BRxx-EXn, reason, impact and rollback before changing scope.

## Feedback Loop
The owner authorized recording new L6 oracle cases for this review.

## Plan / Todo (lot-based)
- [x] Verify the PR base and shared build directories.
- [ ] Fix option and path handling, signatures, text and interpreter recognition.
- [ ] Replay the oracle cases, run both release library suites and check the built core.
- [ ] Remove this scope file before delivery.
