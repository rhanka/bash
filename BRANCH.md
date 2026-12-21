# Fix: PR #383 round-4 review findings (final round)

## Objective
Fix findings 1 and 2 from `review-383-r4.out.md` on `feat/szbc2-sh8e` so `bc2::sites` has zero admission flips relative to the shipped analysis on unclosed extglobs, add a differential guard test covering the fuzz seeds, and document report-only findings 3 to 5 in `spec/lots/SZ-BC2.md` and `tmp/REPORT-fix.md`.

## Scope / Guardrails
- Work inside worktree `tmp/fix-383d` (commits prepared in `tmp/lane-clone`).
- Selective staging, atomic commits (<= 150 changed lines each), no AI/agent attribution.
- Zero Python. All new text in English.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target` only; one heavy build at a time.
- PR diff budget: <= 1,000 changed lines excluding `BRANCH.md` (currently 920 lines).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `test/szbc2-sh8e.test.mjs`
  - `spec/lots/SZ-BC2.md`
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
- [ ] Build baseline default and bc2 cores and reproduce findings 1-5 (plus oracle).
- [ ] Fix findings 1 and 2 in `kernel/src/fiber/bc2/sites.rs`.
- [ ] Add unit tests, node regression tests, and differential fuzz guard test.
- [ ] Document findings 3 to 5 in `spec/lots/SZ-BC2.md`.
- [ ] Verify cargo tests, `node tools/build.mjs`, size-gate, and `szbc2` node suites.
- [ ] Remove `BRANCH.md` in the final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`, delete `tmp/lane-clone`.
