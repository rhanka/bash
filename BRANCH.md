# Feat: Companion Package PR 1 (Scaffold, Shared Helpers, Prefixes)

## Objective
Scaffold the optional zero-dependency `@sentropic/bash-companion` package (provisional name, private until owner confirmation), its shared helpers, and the pass-through prefix commands (`nice`, `nohup`, `ionice`, `setsid`) while keeping `@sentropic/bash` core byte-identical.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in `tmp/lane-clone` on `feat/companion-pr1` (delivered as `tmp/lane.bundle`).
- Atomic commits <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python, zero third-party dependencies, zero `node:*` imports in `src/`.
- All new text in English.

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
  - None
- **Exception process**:
  - Declare exception ID in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none
- conductor/owner: package name `@sentropic/bash-companion` is provisional (`private: true`) pending owner confirmation.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm lane clone, shared target symlinks, and core wasm baseline.
  - [ ] Confirm scope boundaries (no core/host/wit/budget changes).
- [ ] **Lot 1 — Package scaffold**
  - [ ] Add `package.json`, `LICENSE`, `README.md`, and `types/index.d.ts`.
- [ ] **Lot 2 — Shared helpers & prefixes**
  - [ ] Add `src/shared/{opts,bytes,proc,wrap}.js`, `src/prefixes.js`, `src/index.js`.
- [ ] **Lot 3 — Tests & verification**
  - [ ] Add `packages/bash-companion/test/{helpers.mjs,prefixes.test.mjs}` and `test/companion-pr1.test.mjs`.
  - [ ] Verify core build, `test/l1b-exec.test.mjs`, companion tests, and byte-identical `kernel.core.wasm`.
- [ ] **Lot 4 — Finalization**
  - [ ] Remove `BRANCH.md` in the final commit.
  - [ ] Write `tmp/lane.bundle` and `tmp/REPORT.md`.
