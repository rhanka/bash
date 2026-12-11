# fix: bring R6 large-function count back within ceiling

## Objective
CI fails size rule R6 ("23 exceeds ceiling 21"): functions above 6000 B on the
named core. Outline cold arms of the new offenders into `#[inline(never)]`
helpers so the count is at most 21, with no behaviour change.

## Scope / Guardrails
- Scope limited to `kernel/src/**` outlining/splitting only, plus this file.
- Work in a lane clone under the worktree `tmp/`; shared `cargo-target` only.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/**`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/wasm-sections.mjs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Build the named core as `size-budget.json:namedCoreBuild` says.
  - [ ] List functions above 6000 B; compare with `origin/main` for the new ones.
- [ ] **Lot 1 — Outline new R6 offenders**
  - [ ] Move cold arms into separate `#[inline(never)]` functions; no behaviour change.
  - [ ] Lot gate: named-core R6 count at most 21; R1/R3/R4/R5/R10 within ceilings.
- [ ] **Lot N — Final validation**
  - [ ] Kernel cargo tests for touched modules; parity suites of touched commands.
  - [ ] `node tools/build.mjs` builds; report `tmp/REPORT-r6.md` with counts and gzip delta.
