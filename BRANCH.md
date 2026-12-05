# Docs: L6a lot spec (state-coupled builtins)

## Objective
Write `spec/lots/L6a.md`, the lot spec of L6a (PLAN §8: `declare`/`typeset`, `local`, `readonly`,
`export`, `unset`, `eval`, `source`, `exec`, `command`, `builtin`, `read`, `mapfile`), on top of the L5
mechanisms, with slices, option and error tables, limits, oracle cases, gates and a size plan.

## Scope / Guardrails
- Scope limited to the L6a spec document and this branch file.
- Branch work in worktree `tmp/l6a-spec`, branch `docs/l6a-spec`, created from `main` (`3d4cb26`).
- Commits with `.githooks` active; each commit `<= 150` changed lines; no AI/agent attribution.
- Zero Python. All new text in English. No write under `/tmp`. No push from the spec lane.
- just-bash behaviour may be read from `tmp/refs/just-bash` and described in our own words; no code or
  long text is copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L6a.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `wit/**`, `tools/**`, `test/**`, `harness/**`
  - `DIVERGENCES.md`, `plan/**`, `spec/SPEC_EVOL_BASH_SANDBOX.md`, every other `spec/lots/*.md`
  - `docker-compose*.yml`, `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BR06a-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- attention: the PLAN §8 L6a amendment requested by `spec/lots/L5.md` §2 (mechanisms in L5, option
  surfaces in L6a) is a conductor follow-up outside this branch.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l6a-spec` and the hooks path.
  - [x] Confirm scope boundaries; no `BR06a-EXn` exception needed.
- [ ] **Lot 1 — L6a spec**
  - [ ] Lane rules, scope, slices, allowed paths, divergences.
  - [ ] Interfaces consumed from L5 and added by L6a.
  - [ ] Per-builtin option and error tables, limits and sandbox rules.
  - [ ] Oracle cases with the case to slice to feature table; gates; size and `M1` plan; owner questions.
- [ ] **Lot N — Final validation**
  - [ ] Attribution check on the branch range; no forbidden path touched.
  - [ ] PR body = this `BRANCH.md`; owner sign-off; remove `BRANCH.md` before merge.
