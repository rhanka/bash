# Fix PR #232 file command size

## Objective
Reduce gzip size by at least 700 bytes while preserving L9c S6 file behaviour.

## Scope / Guardrails
- Work in the fix-232 local clone. Use release builds and the shared targets.
- Keep existing snapshots, budgets and Track decisions intact.

## Branch Scope Boundaries
- **Allowed Paths (implementation scope)**
  - `kernel/src/cmd/file.rs`
  - `BRANCH.md` for temporary scope only
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, `test/**`, `host/**`, `wit/**`
- **Conditional Paths**
  - All remaining paths require an explicit exception.
- **Exception process**
  - Record BR232-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [ ] Lot 0. Measure main and PR head on the same toolchain.
- [ ] Lot 1. Compact format detection without changing precedence or chunk handling.
- [ ] Lot 2. Check both Rust configurations, release build, size gate and parity.
- [ ] Remove this temporary scope and deliver a verified bundle.
