# Fix: PR #382 round-3 review findings for companion patch

## Objective
Fix the two blocking findings from `review-382-r3.out.md` in
`@sentropic/bash-companion` (`patch`): `\ No newline at end of file` matching
against the target file's EOF newline state, and EOF-truncated hunk bodies
(up to 3 missing trailing context lines). Also note the CRLF suffix, `-Z`, and
context-only newline behavior in the README.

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
- conductor/owner: round-3 review `review-382-r3.out.md`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Reproduce findings 1–2 against host GNU patch 2.8.
- [ ] **Lot 1 — Fixes**
  - [ ] Fix finding 1 (`noEol` matching in `patch-apply.js`).
  - [ ] Fix finding 2 (EOF-truncated hunk padding in `patch-parse.js`).
  - [ ] Update `packages/bash-companion/README.md`.
  - [ ] Add one test per finding in `packages/bash-companion/test/utils-patch.test.mjs`.
- [ ] **Lot 2 — Final validation**
  - [ ] `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`
  - [ ] Remove `BRANCH.md` in the last commit and write `tmp/lane.bundle`.
