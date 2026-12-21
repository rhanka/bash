# Fix: PR #383 round-3 review findings

## Objective
Fix the three blocking findings from `review-383-r3.out.md` on `feat/szbc2-sh8e` so `bc2::sites` matches the shipped analysis reports byte-for-byte on array-literal adjacent words, redirection-only pipeline stages, and `ANALYSIS_ARGV` error precedence, with regression tests for each.

## Scope / Guardrails
- Work inside worktree `tmp/fix-383c` (commits prepared in `tmp/lane-clone`).
- Selective staging, atomic commits (<= 150 changed lines each), no AI/agent attribution.
- Zero Python. All new text in English.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target` only; one heavy build at a time.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `test/szbc2-sh8e.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**:
  - none

## Plan / Todo
- [x] Merge `origin/main` into `feat/szbc2-sh8e`.
- [ ] Reproduce findings 1, 2, and 3 against shipped core and bc2 candidate.
- [ ] Fix findings 1, 2, and 3 in `kernel/src/fiber/bc2/sites.rs`.
- [ ] Add unit and node regression tests for findings 1, 2, and 3.
- [ ] Verify cargo tests, `node tools/build.mjs`, size-gate, and `szbc2` node suites.
- [ ] Remove `BRANCH.md` in the final commit and write `tmp/lane.bundle`.
