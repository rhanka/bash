# Fix: Restore the named core size limits after rg registration

## Objective
Bring R6 to at most 21 and R10 to at most 266 at the existing budget.
Preserve rg and CSV behaviour and reduce the compressed kernel size.

## Scope / Guardrails
- Work in the local lane clone under `tmp/fix-main`. Use the shared release targets.
- Commit via `make commit` with the attribution hook. Use shell and Node only for scripting.
- Keep recorded snapshots, budgets, and gate tooling unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/rg.rs`
  - `kernel/src/cmd/parts/rg_*.rs`
  - `kernel/src/cmd/parts/y_csv*.rs`
  - `kernel/src/cmd/parts/*.rs` for measured size reductions in linked command helpers
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`
  - `.github/workflows/**`, `.githooks/**`, `Dockerfile*`, `docker-compose*.yml`
  - `size-budget.json`, `.track/**`, `tools/**`, `test/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Other kernel sources
- **Exception process**:
  - Declare BRxx-EXn in Feedback Loop with reason, impact, and rollback before expanding scope.

## Feedback Loop
- BR275-EX1 covers `kernel/src/mem/vec.rs`. The named core emits separate storage and budget destruction for many vector types shared by rg and other commands. Consolidate that work in KVec while preserving allocation accounting and element order. Revert the KVec commit to roll back.
- Lane reports measurements, verification and outstanding differences to the conductor in tmp/REPORT.md.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure the merged baseline and locate large bodies and drop glue.
- [ ] Lot 1 — Reduce ownership and separate large routines while retaining command semantics.
- [ ] Lot 2 — Build, run the size gate, kernel library tests and rg and CSV parity tests.
- [ ] Verify commit scope, attribution and bundle. Leave full CI to the conductor.
