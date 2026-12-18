# Fix — L16a-1 S13 tar integration with main

## Objective
Merge origin/main into PR #288 and keep one KVec destructor for both
explicit release and normal drop. Measure tar against the same main build.

## Scope / Guardrails
- Work in tmp/m-288/tmp/lane-clone on feat/l16a1-s13.
- Use the repository commit hook and release builds with shared targets.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - BRANCH.md and kernel/src/mem/vec.rs for the merge resolution.
  - Existing changes from origin/main as part of the merge.
- **Forbidden Paths (must not change in this branch)**
  - .track/**, Makefile, package.json, .github/workflows/**, .githooks/**, LICENSE.
- **Conditional Paths (allowed only with explicit exception)**
  - size-budget.json must match origin/main.
- **Exception process**
  - Record reason, impact and rollback below before expanding scope.

## Feedback Loop
- BR13-EX5 — Keep the approved main budget intact for the size comparison.
  The conductor will apply the pending raise. Revert the merge to roll back.

## Plan / Todo (lot-based)
- [ ] Merge main and retire this temporary scope.
- [ ] Verify both kernel configurations, memory, tar parity and package tests.
- [ ] Compare core, eager JS and named build rules against main.
