# Feature: L15b-1 S8 (Y8) YAML block strings and anchors

## Objective
Decode literal and folded scalars and resolve document-local aliases in the shared jq arena.
Charge expanded members before reuse and reject cycles.

## Scope / Guardrails
- Work in `tmp/plan-y8`, branch `feat/l15b1-s8`, with a local commit clone.
- Use `make commit` with attribution checks. English only. Zero Python or new dependencies.
- Target 525 changed lines outside cases, split before 950, hard cap 1000. Zero shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_block.rs`
  - `kernel/tests/l15b1-s8.rs`
  - `test/l15b1-s8.test.mjs`
  - `test/parity/l15b1-s8.test.mjs`
  - `test/registry/l15b1-s8.json`
  - `test/cases/l15b1-s8/14-block-strings.case.json` (unchanged import)
  - `test/cases/l15b1-s8/14-block-strings.snap.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other paths including registry infrastructure, exclusions, manifests and other slices.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn in Feedback Loop with rationale, impact and rollback before any exception.

## Feedback Loop
- Y3 drives the cursors and Y7 registers the command for full replay.

## Plan / Todo (lot-based)
- [x] Confirm scope, Y1 availability and origin/main baseline.
- [ ] Implement Y8 and check recorded case 14, limits and resumability.
- [ ] Verify release tests, paired build sizes, attribution and bundle. CI runs full checks.
- [ ] Remove this scope file at integration after owner review.
