# Docs: host programs guide

## Objective
Document how an embedder exposes real host programs (node, npm, gh, docker, cargo, python3) as
custom commands, with the security model, a ready-to-use `node:child_process` example, a small
multi-tool helper, and the pitfalls to avoid. Documentation and its test only.

## Scope / Guardrails
- Scope limited to `README.md`, `docs/**`, `test/docs-host*.test.mjs`.
- Make-only workflow; branch work in worktree `tmp/docs-host`.
- Commits via a local lane clone; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `README.md`
  - `docs/**`
  - `test/docs-host*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `types/**`, `size-budget.json`, `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/docs-host` and scope boundaries.
  - [x] No `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Guide and test**
  - [ ] Write `docs/host-programs.md` (security model, child_process example, helper, pitfalls).
  - [ ] Write `test/docs-host.test.mjs` running the example against `node -e`.
  - [ ] Link the guide from `README.md`.
  - Lot gate: `node --test test/docs-host*.test.mjs` green; build still passes.
- [ ] **Lot 2 — Final validation**
  - [ ] Bundle `refs/heads/docs/host-programs`; report in `tmp/REPORT.md`.
  - [ ] Remove `BRANCH.md` in the last commit.
