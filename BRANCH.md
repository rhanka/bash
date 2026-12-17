# Test: Keep L1b memory pressure independent of the command layout

## Objective
Exercise the same Wasm allocation failures as the shell gains command stubs.
Size VFS fills from live usage and preserve the successful operations and error checks.

## Scope / Guardrails
- Work in `tmp/fix-l1b2` and commit only in its local lane clone.
- Use selective staging, `make commit` and the attribution hook.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/l1b-kernel.test.mjs`
  - `test/l2-limits.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/**` only for a confirmed kernel regression.
  - Other tests only for additional fixed fills near a Wasm ceiling.
- **Exception process**:
  - Record a BR1b-EXn entry with rationale, impact and rollback before expanding scope.

## Feedback Loop
- Report any kernel regression or remaining divergence to the conductor.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline and constraints**. Audit ceiling tests and measure release size and R4.
- [ ] **Lot 1 — Layout-independent fills**. Keep all payload, success and failure assertions.
- [ ] **Lot 2 — Validation**. Build and run targeted tests on the branch, both feature
  merges and a larger temporary command layout. Check attribution and deliver the bundle.
