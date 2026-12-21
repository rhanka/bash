# Feat: Companion text utilities (sha512sum and bc)

## Objective
Add `sha512sum` (PR 6) and `bc` (PR 7) to `@sentropic/bash-companion` as lazy, untrusted pure-JS commands (`trusted: false`), matching GNU coreutils `sha512sum(1)` and GNU `bc(1)` semantics with zero dependencies and byte-identical core WASM.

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
- [ ] **Lot 1 — Pure JS sha512sum (PR 6)**
- [ ] **Lot 2 — Arbitrary-precision bc (PR 7)**
- [ ] **Lot 3 — Registration & tests**
- [ ] **Lot 4 — Core build & verification, remove BRANCH.md, bundle**
