# Feat: jq builtins PR 3 — helpers, control & structural combinators

## Objective
Implement the 18 PR 3 jq builtins from `spec/lots/JQB.md` (`toboolean`, `trim`, `ltrim`, `rtrim`,
`bsearch`, `IN`, `INDEX`, `isempty`, `skip`, `until`, `while`, `repeat`, `recurse_down`, `walk`,
`combinations`, `transpose`, `pick`, `isvalid`) with oracle-verified parity against `just-bash` 3.6.0.

## Scope / Guardrails
- Scope limited to `jq_core`, JQB3 parity cases/test, and `spec/lots/JQB.md` (plus `DIVERGENCES.md`
  only if an open divergence remains).
- Commits inside `tmp/lane-clone` on `feat/jq-builtins-3`, each <= 150 changed lines, no AI/agent
  attribution (hook + CI).
- Zero Python. All new text in English.
- Keep `r1`, `r3`, `r4`, `r5`, `r6`, `r10` within `size-budget.json` ceilings without editing
  `size-budget.json`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `test/parity/jqb3.test.mjs`
  - `test/cases/jqb3/**`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle probes**
  - [x] Set up `tmp/lane-clone` with shared cargo targets.
  - [x] Probe all 18 builtins against `just-bash` 3.6.0 oracle adapter.
- [ ] **Lot 1 — Value helpers & combinators**
  - [ ] Implement `toboolean`, `trim`, `ltrim`, `rtrim`, `bsearch`, `combinations`, `transpose`.
- [ ] **Lot 2 — Control & structural builtins**
  - [ ] Implement `IN`, `INDEX`, `isempty`, `isvalid`, `skip`, `until`, `while`, `repeat`,
        `recurse_down`, `walk`, `pick`.
- [ ] **Lot 3 — Tests, oracle snapshots & docs**
  - [ ] Add fuel-invariance/limit unit tests and `test/cases/jqb3` + `test/parity/jqb3.test.mjs`.
  - [ ] Verify cargo test, `node tools/build.mjs`, `node --test`, and `tools/size-gate.mjs`.
  - [ ] Update `spec/lots/JQB.md`, write `tmp/REPORT.md`, remove `BRANCH.md`, bundle.
