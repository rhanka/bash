# Spec — SZ-BC revision 8

## Objective
- [ ] Review revision 7 against BC-0, BC-2a, BC-2b and BC-4a and price the shortest route to a decision.

## Scope / Guardrails
- [x] Work locally in `tmp/sz-bc-plan` on `spec/sz-bc-r8` with the spike worktrees read-only.
- [x] Keep the review and offline diagnostic files under ignored `tmp/`. No reference sources or publication.
- [ ] Use `make commit` with the installed hook and at most 150 changed lines per commit.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `spec/lots/SZ-BC.md`
  - `tmp/**` (ignored local review files only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `kernel/**`, `host/**`, `tools/**`, `proto/**`, `test/**` and `bench/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/SZ.md`
- **Exception process**:
  - [ ] Declare BR00-EXn with reason, impact and rollback before touching a conditional path.

## Feedback Loop
- [x] No scope exception. The owner decides on the proposed spending limits and checkpoints.

## Plan / Todo (lot-based)
- [x] Confirm the base, branch, scope and supplied sources.
- [x] Reconcile gzip measurements, calibration and evidence gaps in `spec/lots/SZ-BC.md`.
- [ ] Revise the lot table, checkpoints and dependencies and check the arithmetic.
- [ ] Complete `tmp/REPORT-plan-review.md` and check the revision, history, scope and attribution.
