# Fix: Companion bc parity against host GNU bc 1.07.1 (PR #377 round 1)

## Objective
Verify every round-1 review finding on PR #377 against host GNU `bc` 1.07.1 and `sha512sum` 0.10.0, then fix confirmed `bc` divergences (unary-minus vs `^` precedence, continue-on-error with exit 0, `ibase` range 2..36 and runtime warnings, lvalue syntax error instead of TypeError) and update tests.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in lane clone `tmp/lane-clone` on `feat/companion-text`.
- Atomic commits <= 150 changed lines; no AI/agent attribution.
- Zero Python, zero `node:*` imports in `src/`. All text in English.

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
- **Conditional Paths**: none.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [ ] **Lot 1 — Fix bc-num error kinds, Modulo by zero, and pow warnings**
- [ ] **Lot 2 — Fix bc-lang precedence, line tracking, lvalues, and statement recovery**
- [ ] **Lot 3 — Fix bc runtime warnings, ibase 2..36, and continue-on-error**
- [ ] **Lot 4 — Update tests against host GNU bc 1.07.1 and verify sha512sum -c**
- [ ] **Lot 5 — Build, run tests, remove BRANCH.md, bundle**
