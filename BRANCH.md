# Fix L9c S1 (L1) — od type parsing

## Objective
Enforce the od format work limit exposed by the review probe past seven octal digits.

## Scope / Guardrails
- Work in tmp/plan-l1 on feat/l9c-s1. Commit via make commit with the hook enabled.
- Use the existing parser and the triplicate parity recorder. No new dependencies.
- Keep the slice under 1,000 changed lines outside cases and 1,800 added gzip bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/od.rs`
  - `test/cases/l9c-s1/**` (new regression pair only)
  - `test/parity/l9c-s1.test.mjs`
  - `test/l9c-s1.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `size-budget.json`, `.track/**`, shared commands, exclusions and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
Report reproduction, test results, size and remaining differences to the conductor.

## Plan / Todo (lot-based)
- [ ] Confirm the format work threshold for multiple formats and operands.
- [ ] Bound the number of byte fields and pin the boundary with recorded cases.
- [ ] Replay the option sweep and run release, parity and size checks.
- [ ] Retire this scope file before handoff.
