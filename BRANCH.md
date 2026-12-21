# Feat: Add unzip companion command (PR 9)

## Objective
Add pure-JS `unzip` to `@sentropic/bash-companion` as a lazy, untrusted command
with Zip Slip guards, zip-bomb caps, CRC-32 checks, and pure-JS inflate fallback.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Work inside `tmp/lane-clone` on branch `feat/companion-unzip`.
- Atomic commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python, zero third-party dependencies, zero `node:*` imports in `src/`.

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
- [x] **Lot 0 — Baseline & scope**
  - [x] Confirm lane clone, shared targets, and scope boundaries.
- [ ] **Lot 1 — Pure-JS CRC-32 and RFC 1951 inflate**
  - [ ] Add `src/utils/inflate.js` with bounded decompression.
- [ ] **Lot 2 — ZIP central directory parser & entry reader**
  - [ ] Add `src/utils/unzip-zip.js` (store + deflate with JS fallback, caps, guards).
- [ ] **Lot 3 — `unzip` CLI, security guards, and registration**
  - [ ] Add `src/utils/unzip.js` and wire into `src/utils/index.js`.
- [ ] **Lot 4 — Tests & validation**
  - [ ] Add `packages/bash-companion/test/utils-arch.test.mjs` and `test/companion-arch.test.mjs`.
  - [ ] Run companion tests, core build, and `test/l1b-exec.test.mjs`.
  - [ ] Remove `BRANCH.md` in the final commit.
