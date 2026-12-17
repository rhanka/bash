# Feature: L16a-1 S10 (A10) bzip2 block transforms

## Objective
Provide bounded first-stage run coding, cyclic rotation sorting by rank doubling
and cumulative-count inversion for the A11 reader and A12 writer.

## Scope / Guardrails
- Work in the local clone under `tmp/plan-a10`. Use `make commit` with hooks enabled.
- English only. No attribution, Python, dependencies or reference sources.
- Keep core gzip growth at zero. Split before 950 lines outside case files.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/bwt.rs`
  - `kernel/tests/l16a1-s10.rs`
  - `test/parity/l16a1-s10.test.mjs`
  - `test/l16a1-s10.test.mjs`
  - `test/registry/l16a1-s10.json`
  - `test/cases/l16a1-s10/29-bwt.case.json` and `29-bwt.snap.json` from origin/spec/remaining only
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other paths including shared registry, exclusions and other slices
- **Conditional Paths (allowed only with explicit exception)**
  - None planned. Record BR16a-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report measurement and replay results to the conductor. A13 owns tar registration.

## Plan / Todo (lot-based)
- [x] Confirm branch base and scope.
- [ ] Import case 29 unchanged and test transforms on fixture bytes.
- [ ] Check tiny fuel, cancellation, malformed blocks, expansion and allocation caps.
- [ ] Verify release builds, library tests, parity, size and attribution. Deliver a local bundle.
