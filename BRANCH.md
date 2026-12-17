# Feature — L16a-1 S12 bzip2 writer

## Objective
Encode bounded BZh9 streams for tar using the A10 transforms and A16 primitives.
Verify case 31 before command registration in A13.

## Scope / Guardrails
- Worktree `tmp/plan-a12`, branch `feat/l16a1-s12`. Use make commit with the hook active.
- Clean room, English, zero dependencies, zero Python, no budget changes.
- Estimate 780 changed lines outside cases. Split before 950, hard cap 1000.
- No growth in shipped gzip-9 core before linkage.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/bz_write.rs`
  - `kernel/tests/l16a1-s12.rs`
  - `test/l16a1-s12.test.mjs`
  - `test/parity/l16a1-s12.test.mjs`
  - `test/registry/l16a1-s12.json`
  - `test/cases/l16a1-s12/31-bzip-write.case.json` (unchanged import)
  - `test/cases/l16a1-s12/31-bzip-write.snap.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All other rows, shared infrastructure and every unlisted path.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BR12-EXn with rationale, impact and rollback before requesting approval.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Import the case and snapshot byte for byte.
- [ ] Implement resumable encoding and verify independent decoding, limits and cancellation.
- [ ] Check both kernel feature sets, parity, release builds and size deltas.
- [ ] Remove this scope file before integration.
