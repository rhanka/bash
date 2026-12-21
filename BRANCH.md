# Feature: companion-patch (PR 8)

## Objective
Add the unified `patch` utility to `@sentropic/bash-companion` (PR 8 of the companion plan), registered as a lazy untrusted descriptor (`trusted: false`) with GNU patch semantics, sandbox path-traversal guards, and zero core/WASM changes.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in worktree `tmp/companion-patch`; commits in `tmp/lane-clone`.
- Atomic commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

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
- None.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/companion-patch` and scope boundaries.
- [ ] **Lot 1 — Unified patch parser (`patch-parse.js`)**
- [ ] **Lot 2 — Hunk matcher & applicator (`patch-apply.js`)**
- [ ] **Lot 3 — CLI, fs I/O, registration & README (`patch.js`, `index.js`, `README.md`)**
- [ ] **Lot 4 — Tests & GNU patch byte-for-byte verification**
- [ ] **Lot 5 — Build check, remove `BRANCH.md`, bundle & report**
