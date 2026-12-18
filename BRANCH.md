# Feature — L15b-1 S5 yq filter evaluation

## Objective
Bind the shared jq evaluator to decoded documents in one arena. Return each result
to Y7 with yq exit status and diagnostics. Keep yq unregistered until Y7.

## Scope / Guardrails
- Work in tmp/plan-y5 via its local clone, with the commit hook active.
- English text, zero Python, no dependencies, no attribution.
- Target 715 lines outside cases, split before 950. Core gzip growth limit 0 B.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_run.rs`
  - `test/cases/l15b1-s5/**` (unchanged 09 and 10 from the spec branch)
  - `test/parity/l15b1-s5.test.mjs`
  - `test/l15b1-s5.test.mjs`
  - `kernel/tests/l15b1-s5.rs`
  - `test/registry/l15b1-s5.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other slices, registry implementation, exclusions and generated bindings
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel files
- **Exception process**:
  - Record BR15b-EXn with reason, impact and rollback before any exception.

## Feedback Loop
The merged J9 and Y3 prerequisites expose five incomplete adapter matches before Y5.

## Plan / Todo (lot-based)
- [ ] Check the pinned 09 and 10 fixtures and compare against main.
- [ ] Poll jq with fuel and expose result order, status and diagnostic policy.
- [ ] Test native snapshots, limits, yields and cancellation.
- [ ] Run both release library suites, parity, build and size checks.
- [ ] Hand off the verified bundle and report for integration and CI.
