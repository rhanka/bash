# Feature — L16d S1 (R1) rg options and file types

## Objective
Parse rg options and publish ordered pattern requests, roots and filters for later slices.
Resolve PR #235 review findings on long values, listing priority, numbers and sort order.

## Scope / Guardrails
- Worktree tmp/plan-r1, branch feat/l16d-s1, commits via make commit in tmp/lane-clone.
- English only, no attribution trailers, no Python, no dependencies, zero core growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_args.rs`
  - `kernel/tests/l16d-s1.rs`
  - `test/l16d-s1.test.mjs`
  - `test/parity/l16d-s1.test.mjs`
  - `test/registry/l16d-s1.json`
  - `test/cases/l16d-s1/{01-options,02-types}.{case,snap}.json` unchanged from origin/spec/remaining
- **Forbidden Paths (must not change in this branch)**
  - All unlisted files, including other slices, registry and build code, spec/lots/**,
    size-budget.json, exclusions, Makefile, package.json, LICENSE, .githooks/**,
    .github/workflows/**, docker-compose*.yml and Dockerfile*.
- **Conditional Paths**
  - None. Declare BR16d-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
- No exceptions. R5 owns registration and full command replay.

## Plan / Todo (lot-based)
- [x] Establish baseline and import the two recorded pairs.
- [x] Implement bounded argument scanning and type selection.
- [ ] Recheck scanner regressions, pinned hashes, release tests, build and size.
- [ ] Conductor removes this scope file before integration.
