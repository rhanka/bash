# Fix: companion unzip review round 1

## Objective
Address blocking findings B1 and B2 from PR #384 review (`review-384-r1.out.md`).

## Scope / Guardrails
- Allowed paths only; no kernel, host, wit, build, or ceiling changes.
- Default core wasm remains byte-identical.
- Zero third-party dependencies, zero `node:*` imports in `packages/bash-companion/src/`.
- Atomic commits <= 150 changed lines; no AI attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**: none.

## Plan / Todo
- [ ] **Lot 1 — Reproduce B1 and B2 against host UnZip 6.00**
- [ ] **Lot 2 — Align unzip host-parity diagnostics, padding, `-t`, `-x`, `-d`, EOCD, and glob edge cases**
- [ ] **Lot 3 — Document B1 (`-p` API-edge-only) and intentional B2 divergences in README**
- [ ] **Lot 4 — Add targeted tests for every B1/B2 finding and verify suite**
- [ ] **Lot 5 — Remove `BRANCH.md` in final commit and emit bundle**
