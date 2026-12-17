# Fix: L16a-1 A5 gzip family review

## Objective
Match the four reporting behaviours in PR #274 review R1 for gzip, gunzip and zcat.

## Scope / Guardrails
- Worktree tmp/plan-a5, branch feat/l16a1-s5, local bundle only.
- Selective staging, make commit, attribution hook, English text and zero Python.
- Keep existing codecs, argument and file policy. Record behaviour through the parity adapter.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/gzip.rs`
  - `test/cases/l16a1-s5/**`
  - `test/parity/l16a1-s5.test.mjs`
  - `test/l16a1-s5.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, `spec/**`, other rows and unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report the A5 size overrun and remaining differences to the conductor.

## Plan / Todo (lot-based)
- [ ] Probe verbose replacements, list output, stdin diagnostics and recursive names.
- [ ] Add oracle regressions and fix each finding in A5.
- [ ] Run both release library suites, build and targeted Node tests.
- [ ] Compare size and panic counts, remove temporary scope and verify the bundle.
