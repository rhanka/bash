# Fix: merge-train 2 integration regressions

## Objective
Restore near-ceiling cancellation, instance-local trap handling, and mounted
listing work accounting on PR #141 while preserving approved parity behavior.

## Scope / Guardrails
- Use the lane clone and shared Cargo targets for release builds.
- Commit with the attribution hook enabled. Deliver a fast-forward bundle.
- Keep R6 at or below 21 and measure the core gzip and R4 deltas.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/**`
  - `host/core/**`
  - `test/l1b-kernel.test.mjs`
  - `test/l1b-membrane.test.mjs`
  - `test/la1-shell.test.mjs`
  - `test/cases/train2-fix/**`
  - `test/parity/train2-fix.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BR141-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- The lane brief specifies scoped verification and bundle delivery.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Reproduce the three failures and attribute them to first-parent changes.
- [ ] **Lot 1 — Integration fixes**
  - [ ] Preserve cancellation output, trap isolation, and mounted listing limits.
- [ ] **Lot 2 — Final validation**
  - [ ] Run the release build, scoped Node and kernel tests, and size measurements.
  - [ ] Verify the fast-forward bundle and write the lane report.
