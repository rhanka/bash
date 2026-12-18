# Fix: L16a-1 A5 gzip byte output

## Objective
Preserve exact gzip, gunzip and zcat bytes through redirected files and
pipelines, including chunks containing the shell's surrogate sentinel.

## Scope / Guardrails
- PR #274, feat/l16a1-s5, local clone under tmp/plan-a5.
- Use shared release targets, selective staging and the attribution hook.
- Preserve host byte output, text captures, limits and codec behaviour.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/gzip.rs`
  - `kernel/src/fiber.rs`, `kernel/src/fiber/{fdio,fdtab,fd_sched,vm}.rs`
  - `test/l16a1-s5.test.mjs`, `test/parity/l16a1-s5.test.mjs`
  - `test/cases/l16a1-s5/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, codecs, judges and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Document BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- Report reproduction, exact bytes, resource counts and divergences.

## Plan / Todo (lot-based)
- [x] Reproduce the defect and identify the conversion in descriptor routing.
- [ ] Separate archive bytes from text conversion at file and pipe writes.
- [ ] Add multi-block and oracle regressions, run release suites and size checks.
- [ ] Retire this scope and verify the fast-forward bundle.
