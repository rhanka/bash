# Feature: L16a-1 S20 tar archive cursor and listing

## Objective
Read validated members in archive order, select by name and format listings.
Verify the transformations against l16a1-s20/39-tar-read before A13 registers tar.

## Scope / Guardrails
- Branch feat/l16a1-s20 in tmp/plan-a20. Commit via make commit with hooks.
- Clean-room Rust, English text, no Python, dependencies or attribution trailers.
- Stop at zero gzip core growth. Aim for 580 lines outside case files.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (local scope only)
  - `kernel/src/cmd/parts/tar_list.rs`
  - `kernel/tests/l16a1-s20.rs`
  - `test/l16a1-s20.test.mjs`
  - `test/parity/l16a1-s20.test.mjs`
  - `test/registry/l16a1-s20.json`
  - `test/cases/l16a1-s20/39-tar-read.case.json` (unchanged import)
  - `test/cases/l16a1-s20/39-tar-read.snap.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/lots/**`
  - Exclusions, manifests, generated bindings, other rows and all other paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BR20-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report integration constraints and parity differences to the conductor.

## Plan / Todo (lot-based)
- [ ] Confirm baseline and import the pinned case.
- [ ] Implement A20 using A6 headers, A7 selection and bounded work.
- [ ] Test malformed archives, limits, cancellation and one-unit polls.
- [ ] Check release tests, case hashes, build, size and attribution.
- [ ] Deliver verified bundle. Conductor removes local scope before integration.
