# Fix PR #284 integration for L15b-1 S3 (Y3)

## Objective
Merge origin/main into the reviewed YAML reader branch and verify size and behavior.

## Scope / Guardrails
- Work in the lane clone on feat/l15b1-s3 with the shared release targets.
- Preserve the Y3 reader and snapshots. Adopt the base size budget unchanged.

## Branch Scope Boundaries
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` for temporary scope
  - `kernel/src/mem/vec.rs` and `kernel/src/cmd/parts/rg_walk.rs` for merge resolution
  - `kernel/src/cmd/support/hashsum_check.rs` for the existing R6 adjustment
  - `size-budget.json` only to accept origin/main
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `.track/**`, recorded cases and build recipes
- **Conditional Paths**
  - Other kernel changes require an exception with rationale, impact and rollback.

## Feedback Loop
Record scope exceptions here before changing a conditional path.

## Plan / Todo (lot-based)
- [ ] Measure the origin/main release and named core.
- [ ] Resolve the merge and remove this temporary scope.
- [ ] Run both library suites, release build, size gate and targeted Node tests.
