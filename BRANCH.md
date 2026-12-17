# Chore: Temporarily raise the Gate L2 cold-path JS budget

## Objective
Apply the 17/12 owner decision for L16b curl N7 fetch metadata in PR #251.
Raise only B_cold from 59,000 B to 61,000 B until the size-reduction lot recovers the increase.

## Scope / Guardrails
- Work in `tmp/bcold` on `chore/bcold-61000`. Commit in the lane clone with the attribution hook enabled.
- Keep the local integration merge out of the bundle.
- Use English for all changes and Node or shell for validation.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/measure-l2.mjs`
  - `test/measure-l2.test.mjs`
  - `spec/SPEC_EVOL_BASH_SANDBOX.md`
  - `spec/lots/L12.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`
  - `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`
  - `kernel/**`, `host/**`, `bench/**`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - All other tracked paths.
- **Exception process**:
  - Record a `BR12-EXn` exception with reason, impact and rollback in the feedback loop before expanding scope.

## Feedback Loop
- Owner approved the temporary increase on 17/12. Report any other JS overrun without changing its budget.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline** Measure the release kernel gzip size and R4 panic sites on the base revision.
- [ ] **Lot 1 — Gate L2** Update the limit, boundary fixtures and both specifications.
- [ ] **Lot 2 — Validation** Build with `origin/feat/l16b-s7` merged locally, run the focused tests,
  compare the five JS metrics with their budgets and verify the branch bundle.
