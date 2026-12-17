# Feature: L9c S2 strings

## Objective
Implement the standard strings command and replay the five L2 oracle groups from L9c §5.2.

## Scope / Guardrails
- Work in tmp/plan-l2 on feat/l9c-s2 with local clone commits via make commit and the hook active.
- Use English text, zero Python, no attribution and no third-party dependencies.
- Stop at +1550 gzip core bytes. Estimate 480 lines outside test/cases, split before 950.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/strings.rs`
  - `kernel/tests/l9c-s2.rs`
  - `test/cases/l9c-s2/**` (unchanged pairs from origin/spec/remaining)
  - `test/l9c-s2.test.mjs`
  - `test/parity/l9c-s2.test.mjs`
  - `test/registry/l9c-s2.json`
- **Forbidden Paths (must not change in this branch)**:
  - All other paths including Makefile, package.json, LICENSE, .githooks/**, .github/workflows/**,
    Dockerfile*, docker-compose*.yml, size-budget.json, spec/**, shared registry and parity exclusions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BRxx-EXn in Feedback Loop with reason, impact and rollback before any exception.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure origin/main and import the recorded cases.
- [ ] Lot L9c S2 — Parse flags, scan printable runs, format offsets and preserve earlier output on error.
- [ ] Final validation — Run both release library suites, registration, parity and limit tests.
- [ ] Record paired size and attribution checks. Leave full checks to CI and remove scope before merge.
