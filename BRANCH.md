# Feat: Companion Virtual System Inspection Commands (PR 2)

## Objective
Implement PR 2 of the companion plan: the 8 deterministic virtual system inspection commands (`pgrep`, `ps`, `df`, `uptime`, `id`, `nproc`, `pkill`, `free`) in `packages/bash-companion/src/sys.js`, wired into `src/index.js` as lazy `LazyCommand` descriptors with `trusted: false`.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in lane clone inside `tmp/lane-clone`; commit <= 150 changed lines per commit.
- No AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero third-party dependencies and zero `node:*` imports in `src/`.
- Strictly deterministic sandbox inspection; zero host access.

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
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none
- conductor/owner: none

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm scope boundaries and create `BRANCH.md`.
- [ ] **Lot 1 — Virtual system commands (`src/sys.js`)**
  - [ ] Add `id`, `nproc`, `uptime` and `sysCommands()` scaffold.
  - [ ] Add `df` and `free`.
  - [ ] Add `ps`, `pgrep`, and `pkill`.
- [ ] **Lot 2 — Wiring, exports, types, README**
  - [ ] Wire `sysCommands` into `src/index.js` and update PR 1 / PR 4 tests.
  - [ ] Update `packages/bash-companion/package.json`, `types/index.d.ts`, `README.md`.
- [ ] **Lot 3 — Tests & validation**
  - [ ] Add `test/companion-pr2.test.mjs` and `packages/bash-companion/test/sys.test.mjs`.
  - [ ] Verify core build, `test/companion*.test.mjs`, `packages/bash-companion/test/*.test.mjs`, `test/l1b-exec.test.mjs`.
  - [ ] Check attribution and remove `BRANCH.md` in the final commit.
