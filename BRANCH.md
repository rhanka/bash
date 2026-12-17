# Feature — L15b-3 S2 CSV and TSV reader

## Objective
Decode bounded delimited documents into ordered yq values using the Y1 interface.

## Scope / Guardrails
- Work in tmp/plan-i2 on feat/l15b3-s2. Leave activation to I4.
- Commit via make commit with the project hook. Use English and no attribution.
- Use the pinned case pairs, release builds and shared targets. No Python.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_csv.rs`
  - `kernel/tests/l15b3-s2.rs`
  - `test/l15b3-s2.test.mjs`
  - `test/parity/l15b3-s2.test.mjs`
  - `test/registry/l15b3-s2.json`
  - `test/cases/l15b3-s2/**` (unchanged pairs from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths including other slices, spec/lots, registry infrastructure and size-budget.json
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `docker-compose*.yml`, `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback in the feedback loop before any exception.

## Feedback Loop
- PR #265, round 1. Fix CSV reader findings in y_csv.rs with native regression tests.
- Keep the original case pairs unchanged. No exceptions requested.

## Plan / Todo (lot-based)
- [x] Confirm scope, Y1 contract and PR baseline.
- [x] Read quoted records, infer delimiters, type cells and enforce CSV limits.
- [ ] Cover record endings, quote recovery, empty records, delimiters and BOMs.
- [ ] Verify cases 03 and 04, kernel suites and zero shipped growth.
- [ ] Remove the branch scope file at integration.
