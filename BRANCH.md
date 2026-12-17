# Feature: L15b-3 S3 (I3) CSV output for yq

## Objective
Write ordered object and array records through the Y1 document interface.
Replay the five pinned probes and the review regressions before I4 links the dispatcher.

## Scope / Guardrails
- Work in tmp/plan-i3 on feat/l15b3-s3, based on Y1.
- Use make commit with hooks enabled. English text, zero Python and no dependencies.
- Keep shipped core growth at zero and split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_csv_out.rs`
  - `kernel/tests/l15b3-s3.rs`
  - `test/l15b3-s3.test.mjs`
  - `test/parity/l15b3-s3.test.mjs`
  - `test/registry/l15b3-s3.json`
  - `test/cases/l15b3-s3/05-csv-out.{case,snap}.json` (unchanged import)
  - `test/cases/l15b3-s3/07-csv-fields.{case,snap}.json` (review probes)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths including Makefile, package.json, .github/workflows/**,
    .githooks/**, LICENSE, spec/**, size-budget.json and shared registry files.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Record BRxx-EXn, reason, impact and rollback here before a scope exception.

## Feedback Loop
BR03-EX1 adds a case pair to capture review findings without changing case 05.
It affects I3 tests only. Revert the pair and its replay entries together to roll back.

## Plan / Todo (lot-based)
- [ ] Record paired core sizes and rule counts against origin/main.
- [ ] Implement CSV output with metered scans and bounded growth.
- [ ] Run release library tests in both configurations and validate case 05.
- [ ] Leave activation to I4 and scope removal to integration.
