# Feature: L16d S3 recursive rg candidate selection

## Objective
Resolve search roots and yield sorted file candidates through a resumable VFS walk.
Cover 05-files and 06-ignore before R5 registers rg.

## Scope / Guardrails
- Work in tmp/plan-r3 on feat/l16d-s3. Commit via make commit with hooks enabled.
- English text, zero Python, no third-party dependencies. Stop at zero core growth.
- Split before 950 changed lines outside cases. The absolute limit is 1,000.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_walk.rs`
  - `kernel/tests/l16d-s3.rs`
  - `test/l16d-s3.test.mjs`
  - `test/parity/l16d-s3.test.mjs`
  - `test/registry/l16d-s3.json`
  - `test/cases/l16d-s3/{05-files,06-ignore}.{case,snap}.json` (verbatim import only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All other paths, including other slices, exclusions and generated bindings.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback in Feedback Loop first.

## Feedback Loop
- No scope exceptions.

## Plan / Todo (lot-based)
- [ ] Import frozen oracle pairs and validate hashes.
- [ ] Implement bounded traversal with R1 and R7. Test native candidates and limits.
- [ ] Verify both kernel configurations, release size and attribution. Hand off bundle.
- [ ] Remove branch scope before integration by the conductor.
