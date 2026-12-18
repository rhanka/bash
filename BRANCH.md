# Feature — L16a-1 S9 tar changes

## Objective
Splice validated tar records for append and update. Select compression for A13
and reproduce the observed errors before changing an archive.

## Scope / Guardrails
- Work in tmp/plan-a9 on feat/l16a1-s9, with commits via make commit in tmp/lane-clone.
- English text, no attribution trailers, zero Python and no new dependencies.
- Stop at zero shipped core growth. Split before 950 changed non-fixture lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_change.rs`
  - `kernel/tests/l16a1-s9.rs`
  - `test/l16a1-s9.test.mjs`
  - `test/parity/l16a1-s9.test.mjs`
  - `test/registry/l16a1-s9.json`
  - `test/cases/l16a1-s9/*` only as recorded in origin/spec/remaining
- **Forbidden Paths (must not change in this branch)**
  - All other files including Makefile, package.json, LICENSE, .githooks/**,
    .github/workflows/**, Dockerfile*, docker-compose*.yml, size-budget.json,
    spec/lots/**, registry infrastructure, exclusions and other rows' modules.
- **Conditional Paths (allowed only with explicit exception)**
  - None requested.
- **Exception process**
  - Record BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
Report blockers and differences to the conductor for owner review.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and import 27-append and 28-gzip unchanged.
- [ ] Test splice, limits, resumptions and codec selection before registration.
- [ ] Verify release tests, build, sizes and attribution. Leave tar registration
      and full command replay to S13 and scope removal to integration.
