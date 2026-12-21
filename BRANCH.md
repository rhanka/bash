# Fix: PR #382 round-2 review findings for companion patch

## Objective
Fix the three blocking findings from `review-382-r2.out.md` in
`@sentropic/bash-companion` (`patch`): create-when-exists (`-f`/`-t`),
delete-when-missing (default/`-N`/`-f`/`-t`), and `.rej`/`.orig` symlink
handling, plus document the noted GNU patch 2.8 divergences in the README.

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
- conductor/owner: round-2 review `review-382-r2.out.md`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Reproduce findings 1–3 against host GNU patch 2.8.
- [ ] **Lot 1 — Fixes**
  - [ ] Fix finding 1 (`-f`/`-t` create-when-exists) and finding 2 (delete-when-missing).
  - [ ] Fix finding 3 (`.rej`/`.orig` symlink semantics).
  - [ ] Update `packages/bash-companion/README.md` with accurate divergence notes.
  - [ ] Update/add tests for every finding.
- [ ] **Lot 2 — Final validation**
  - [ ] `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`
  - [ ] Remove `BRANCH.md` in the last commit and write `tmp/lane.bundle`.
