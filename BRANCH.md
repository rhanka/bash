# fix: make test/l8a-redos.test.mjs load-independent

## Objective
Replace tight absolute wall-clock assertions (50 ms / 20 ms) in `test/l8a-redos.test.mjs` with deterministic kernel `maxWorkUnits` bounds, `statusProbe` limit-charge checks, `N` vs `4N` linear scaling checks (following `test/l3-caps.test.mjs`), and a generous CI-factored wall-clock safety net.

## Scope / Guardrails
- Scope limited to `test/l8a-redos.test.mjs`, `BRANCH.md`, and `.track/**`.
- Make-only workflow; branch work in worktree `tmp/l8a-gate`.
- No AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/l8a-redos.test.mjs`
  - `BRANCH.md`
  - `.track/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**` (only touched transiently and restored to verify gate failure when bound is removed)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None required; all persisted changes stay within Allowed Paths.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l8a-gate` and scope boundaries.
  - [x] Read `test/l3-caps.test.mjs` and `test/timing.mjs` for repo conventions.
- [x] **Lot 1 — Load-independent L8a ReDoS/cap gates**
  - [x] Update `test/l8a-redos.test.mjs` with `maxWorkUnits` bounds, `statusProbe()`, `N` vs `4N` scaling, and `ABS_CAP_MS` safety net.
  - [x] Temporarily break the bound, observe gate failure, restore the bound.
  - [x] Lot gate: `node --test test/l8a-redos.test.mjs` + `make check` + `harness check scope`.
- [ ] **Lot 2 — Final validation**
  - [x] `make check` green and `harness check scope` green.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
