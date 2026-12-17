# Feature: L9c S5 disk usage

## Objective
Correct the four round-one review findings for du and replay the pinned L5 cases and new regressions.

## Scope / Guardrails
- Work in tmp/plan-l5 on feat/l9c-s5. Use make commit with the hook active.
- Clean-room Rust, zero dependencies, no Python. English text and commits.
- Report growth above +2350 gzip core bytes to the conductor. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/du.rs`
  - `kernel/tests/l9c-s5.rs`
  - `test/l9c-s5.test.mjs`
  - `test/parity/l9c-s5.test.mjs`
  - `test/registry/l9c-s5.json`
  - `test/cases/l9c-s5/**` (keep the five pinned pairs unchanged)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - All other paths including size budgets, specs, shared registry, exclusions and other slices.
- **Conditional Paths (allowed only with explicit exception)**:
  - None currently requested.
- **Exception process**:
  - Declare BRxx-EXn in Feedback Loop with reason, impact and rollback before any exception.

## Feedback Loop
- BR05-EX1 adds four review cases with recorder output to verify #229. Remove the new pairs to roll back.
- Report blockers and size stops to the conductor for owner review.

## Plan / Todo (lot-based)
- [ ] Fix child ordering, symlink operands, summary depth and empty labels.
- [ ] Verify native, registry, parity and size results. Leave full checks to CI.
- [ ] Remove branch scope before integration.
