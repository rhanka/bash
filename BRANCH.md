# Fix: PR #382 round-4 review findings for companion patch

## Objective
Fix the blocking finding B1 from `review-382-r4.out.md` in
`@sentropic/bash-companion` (`patch`): clamp the hunk-match offset search
center to `[0, lines.length]` so untrusted hunk-header line numbers cannot
trigger an unbounded O(oldStart) loop. Document minor divergences N1-N3 in
`packages/bash-companion/README.md`.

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
- conductor/owner: round-4 review `review-382-r4.out.md`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Merge `origin/main` into `feat/companion-patch`.
  - [ ] Reproduce B1 before fixing (waiting on build).
- [ ] **Lot 1 — Fixes**
  - [ ] Clamp `searchCenter` to `[0, lines.length]` in `patch-apply.js`.
  - [ ] Add regression test for huge `oldStart` in `utils-patch.test.mjs`.
  - [ ] Document N1-N3 in `packages/bash-companion/README.md`.
- [ ] **Lot 2 — Final validation**
  - [ ] `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`
  - [ ] Keep PR diff <= 1,000 changed lines excluding `BRANCH.md`.
  - [ ] Remove `BRANCH.md` in the last commit and write `tmp/lane.bundle`.
