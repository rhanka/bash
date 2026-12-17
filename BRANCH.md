# Feature — L16a-1 S11 (A11) bzip2 reader

## Objective
Decode bzip2 blocks for the future tar reader, reusing S10 and S16. Verify
selectors, code lengths, block bounds and checksums with resumable work.

## Scope / Guardrails
- Work in tmp/plan-a11 on feat/l16a1-s11 and commit via make commit with hooks.
- English text, no attribution, no Python, no dependencies or host access.
- Stop at zero shipped growth. Leave command registration and VFS work to S13.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (branch-local)
  - `kernel/src/cmd/parts/bz_read.rs`
  - `kernel/tests/l16a1-s11.rs`
  - `test/l16a1-s11.test.mjs`
  - `test/parity/l16a1-s11.test.mjs`
  - `test/registry/l16a1-s11.json`
  - `test/cases/l16a1-s11/{30-bzip-read,40-bzip-vector}.{case,snap}.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - Other slices, generated bindings, manifests, exclusions and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Document BR11-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [x] Check base, prerequisites, scope and recorded case IDs.
- [ ] Decode, invert and validate multiple blocks within fuel and memory limits.
- [ ] Test vectors, malformed inputs, limits and cancellation.
- [ ] Compare release builds, check attribution and deliver the bundle.
- [ ] Conductor removes BRANCH.md before integration and runs full CI.
