# Docs: L5 interpreter semantics lot spec

## Objective
Write `spec/lots/L5.md`, the build spec for lot L5 (interpreter semantics: redirections and fd table,
functions, subshells, `set`/`shopt`, errexit, traps subset, arrays, namerefs, special-builtin precedence,
builtin dispatch coverage), with the same structure and rigor as `spec/lots/L4.md`.

## Scope / Guardrails
- Scope limited to the L5 lot spec and this branch file.
- Make-only workflow; branch work in worktree `tmp/l5-spec`.
- Commits via the `.githooks` hook; no AI/agent attribution (hook + CI). Each commit is at most 150 lines.
- Zero Python. All new text in English.
- Clean-room: reference behaviour is described in our own words; no reference source is copied. Oracle
  outputs that are not recorded yet are marked "to record".

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L5.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `wit/**`, `test/**`, `tools/**`, `harness/**`
  - `DIVERGENCES.md`, `plan/**`, `spec/SPEC_*.md`, other `spec/lots/*.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BR05S-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none yet
- conductor/owner: owner questions are listed in `spec/lots/L5.md` §9

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l5-spec` on `docs/l5-spec` from main `6910dde`.
  - [x] Scope boundaries declared; no exception needed.
- [x] **Lot 1 — L5 spec**
  - [x] Header, lane rules, scope and slice plan.
  - [x] Allowed paths, divergences, interfaces.
  - [x] Behavioural specification per area.
  - [x] Oracle case list, gates, size and M1 plan, owner questions.
- [ ] **Lot N — Final validation**
  - [ ] `make check` unaffected (docs only).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
