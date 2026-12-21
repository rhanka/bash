# Fix: companion-patch round-1 review findings (PR #382)

## Objective
Fix all blocking round-1 review findings on PR #382 (`feat/companion-patch`): pure-insertion hunk positioning, operator-supplied path containment (`-o`, `-r`, `-d`, `-i`, positional `ORIGFILE`) and README accuracy, and refusing to patch through symlinks like GNU patch 2.8.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in worktree `tmp/fix-382`; commits in `tmp/lane-clone`.
- Atomic commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- PR total <= 1,000 changed lines vs `origin/main`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- Round 1 review (`CHANGES-REQUIRED`):
  1. Pure-insertion hunks apply at the wrong position or fail (`@@ -0,0 +1,2 @@`, `@@ -3,0 +4,2 @@`).
  2. Path guard bypassable via `-o`, `-r`, `-d`, `-i`, and positional `ORIGFILE`; README claim must match exact behavior.
  3. Symlinked target files are patched through instead of refused like GNU patch.
  4. Review cheap non-blocking parity items (e.g. `-R` prompt word, empty stripped name).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Merge `origin/main` & baseline**
- [ ] **Lot 1 — Fix pure-insertion hunk positioning (`patch-apply.js`)**
- [ ] **Lot 2 — Enforce operator path containment & README accuracy (`patch.js`, `README.md`)**
- [ ] **Lot 3 — Refuse symlinks like GNU patch (`patch.js`)**
- [ ] **Lot 4 — Tests matching host GNU patch byte for byte**
- [ ] **Lot 5 — Verify suite, remove `BRANCH.md`, bundle & report**
