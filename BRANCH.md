# Feature: L16a-1 S5 gzip family integration

## Objective
Register gzip, gunzip and zcat with one resumable frame and replay the gzip oracle.

## Scope / Guardrails
- Worktree tmp/plan-a5, branch feat/l16a1-s5. Use make commit and the attribution hook.
- Use only existing codecs, file policy and argument helpers. Zero Python or new dependencies.
- Stop for review at +14,100 gzip core bytes. Split before 950 lines outside test/cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/gzip.rs`
  - `test/cases/l16a1-s5/**` (unchanged from origin/spec/remaining)
  - `test/l16a1-s5.test.mjs`
  - `test/parity/l16a1-s5.test.mjs`
  - `kernel/tests/l16a1-s5.rs`
  - `test/registry/l16a1-s5.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All other rows, shared infrastructure, bindings, exclusions and unlisted files.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback in Feedback Loop before an exception.

## Feedback Loop
- Refer size stops or oracle ambiguities to the conductor for owner review.

## Plan / Todo (lot-based)
- [ ] Confirm base size, prerequisites and pinned cases 17–19.
- [ ] Integrate the gzip family, ordered operands, traversal and stream handling.
- [ ] Run both kernel library suites, build, registry and parity tests, and compare sizes.
- [ ] Verify attribution and bundle. CI runs the full gate before integration.
