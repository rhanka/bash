# Integration: Parity train 3

## Objective
Merge the approved history and test builtin slices and verify their combined behavior and release size.

## Scope / Guardrails
- Work in the lane clone and preserve the approved branch history through merge commits.
- Use the shared Cargo targets and the targeted test suites from the lane brief.
- Keep integration commits atomic, zero Python, and all new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `DIVERGENCES.md`
  - `kernel/src/**`
  - `kernel/build.rs`
  - `test/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception)**:
  - `host/**`
  - `tools/**`
- **Exception process**:
  - Declare a scoped exception with rationale, impact, and rollback before editing a conditional path.

## Feedback Loop
Record integration exceptions here if needed.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**: Measure the origin/main release and record its panic-site count.
- [ ] **Lot 1 — Merge train**: Merge PRs #129 and #130 and reconcile the combined registries and tests.
- [ ] **Lot 2 — Final validation**: Remove BRANCH.md, build, run targeted tests, measure release size and R6, and verify the bundle.
