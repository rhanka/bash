# Feature: L16a-1 S6 tar headers

## Objective
Implement the bounded tar header and extension codec for A6. Preserve the
oracle pairs for cases 20 and 21 and test header behavior before registration.
Round 1 (B1) covers legacy signed checksums on read. Keep unsigned emission
and reject empty, zero, negative or mismatched checksums.

## Scope / Guardrails
- Work in tmp/plan-a6 and commit via make commit in its local clone.
- English text, zero Python, no dependencies, no attribution trailers.
- Stop at any shipped growth. Split before 950 lines outside test/cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_header.rs`
  - `kernel/tests/l16a1-s6.rs`
  - `test/l16a1-s6.test.mjs`
  - `test/parity/l16a1-s6.test.mjs`
  - `test/registry/l16a1-s6.json`
  - `test/cases/l16a1-s6/**` (unchanged import only)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including other slices, specs, registry, exclusions,
    size-budget.json, Makefile, package.json, LICENSE, .github/workflows/**,
    .githooks/**, Dockerfile* and docker-compose*.yml.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR16a-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- No exceptions requested.

## Plan / Todo (lot-based)
- [x] Confirm baseline and import the two pinned pairs.
- [x] Encode and validate ustar and extended records with checked offsets.
- [ ] Reproduce B1 with a binary name and test both checksum conventions.
- [ ] Verify native vectors, limits, library tests and paired release sizes.
- [ ] Leave command registration and full archive replay to A13.
