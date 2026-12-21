# Fix: PR #382 round-5 review findings for companion patch

## Objective
Fix blocking finding B2 from `review-382-r5.out.md` in `@sentropic/bash-companion`
(`patch`): `-o FILE` and explicit `-r FILE` must refuse with exit `2` when the
parent directory does not exist instead of creating missing parent directories.
Handle and/or document non-blocking findings N4-N6 in `packages/bash-companion/README.md`.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Work in `tmp/lane-clone`; commit atomically (<= 150 changed lines each), no AI attribution.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- subagent/agent: none
- conductor/owner: round-5 review `review-382-r5.out.md`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Merge `origin/main` into `feat/companion-patch`.
  - [ ] Build `dist/js` and reproduce B2 (plus probe N4-N6) against host GNU patch 2.8.
- [ ] **Lot 1 — Fixes & docs**
  - [ ] Refuse missing parent directories for `-o` and explicit `-r` (keep `ensureParent` for `/dev/null` creates and default `.rej`).
  - [ ] Add regression tests for B2 (and any fixed N4-N6 finding).
  - [ ] Document any remaining N4-N6 gaps in `packages/bash-companion/README.md`.
- [ ] **Lot 2 — Final validation**
  - [ ] `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`
  - [ ] Keep PR diff <= 1,000 changed lines excluding `BRANCH.md`.
  - [ ] Remove `BRANCH.md` in the last commit and write `tmp/lane.bundle`.
