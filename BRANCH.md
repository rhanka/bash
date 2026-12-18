# Fix L15b-1 S3 (Y3) size gates after integration

## Objective
Restore R6 and R10 on PR #284 while preserving the shell and YAML behavior.

## Scope / Guardrails
- Work in the local clone under `tmp/plan-y3`. Use release builds and the shared targets.
- Keep the size budget, Track records, build recipe and recorded cases unchanged.

## Branch Scope Boundaries
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` for temporary scope
  - `kernel/src/cmd/rg.rs` and `kernel/src/cmd/parts/rg_*.rs` for the linked search implementation
  - `kernel/src/cmd/support/hashsum_check.rs` to separate checksum verification from data mode
  - `kernel/src/mem/vec.rs` for sharing the existing vector deallocation path
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `.track/**`
- **Conditional Paths**
  - Other kernel paths require a documented exception with reason, impact and rollback.

## Feedback Loop
Record scope exceptions here before making changes.

## Plan / Todo (lot-based)
- [ ] Compare origin/main and the merged Y3 head using the base judges.
- [ ] Outline large functions and reduce repeated drop code.
- [ ] Run both release library suites, build and check size and parity.
- [ ] Remove this temporary scope before integration.
