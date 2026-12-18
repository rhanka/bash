# Feature — L16a-1 S13 tar integration

## Objective
Register tar and compose the A6–A12 and A16–A20 archive stages with the shared
gzip codecs. Verify stream, VFS and compressed operations against the oracle.

## Scope / Guardrails
- Work in tmp/plan-a13 on feat/l16a1-s13, with commits via make commit in tmp/lane-clone.
- English text, no attribution trailers, zero Python and no new dependencies.
- Stop for review at 22,800 gzip core bytes. Split before 950 changed non-fixture lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/tar.rs`
  - `kernel/tests/l16a1-s13.rs`
  - `test/l16a1-s13.test.mjs`
  - `test/parity/l16a1-s13.test.mjs`
  - `test/registry/l16a1-s13.json`
  - `test/cases/l16a1-s13/*` only as recorded in origin/spec/remaining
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
- [ ] Measure origin/main and import 32-integration unchanged.
- [ ] Register tar, connect resumable stages and replay all tar groups.
- [ ] Verify release tests, build, sizes and attribution before integration.
