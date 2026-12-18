# Fix local output writes in L14a S6

## Objective
Restore the main branch behaviour of command output files in PR #200.
Keep AWK redirects from replacing directories.

## Scope / Guardrails
- Work in the local clone under `tmp/fix-200` and deliver a fast-forward bundle.
- Use the shared release targets, serialize builds and keep the commit hook active.
- Keep existing parity expectations, size budgets and Track records intact.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/cmd/awk.rs`
  - `test/l14a-s6.test.mjs`
  - `test/cases/l14a-s6-fix/12-*`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `size-budget.json`
  - `.track/**`
  - `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Other kernel, host and test files
- **Exception process**:
  - Record BR200-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Bisect the shared write change and compare main with the PR.
- [ ] Lot 1 — Test command output and AWK redirects on directory paths.
- [ ] Lot 2 — Restore explicit offsets for ordinary local overwrites.
- [ ] Lot 3 — Verify both kernel configurations, build, run parity and all Node tests,
      measure size, remove the scope file and verify the bundle.
