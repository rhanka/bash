# Feat: L14a S1 — AWK lexer, parser scaffolding, BEGIN literal print

## Objective
Slice S1 of lot L14a (AWK core): lexer, parser scaffolding, BEGIN blocks and
literal `print`, basic diagnostics and parser budgets. Test-only on the
shipping path (native entry under `kernel/src/cmd/awk/`); no command
registration until S4.

## Scope / Guardrails
- Scope limited to slice S1 of `spec/lots/L14a.md` (groups 01a, 02a, 04a,
  05a, 06, 73a) and the sections it cites (§§2, 4.1, 5.1–5.2, 5.8, 5.9, 6.1, 7).
- Make-only workflow; branch work in worktree `tmp/l14a-s1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Public syntax awaiting a later owning slice returns an ordinary command
  diagnostic and status 1 through the native test entry.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk/**`
  - `kernel/src/cmd/mod.rs` (temporary test-module declaration only)
  - `kernel/tests/awk*`
  - `test/l14a*.test.mjs`
  - `test/parity/l14a*.test.mjs`
  - `test/cases/l14a-s1/**`
  - `BRANCH.md`
  - `tmp/REPORT.md` (git-ignored, not committed)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/limits.rs` (parser-limit indices are read by literal index, no edit planned)
  - `kernel/src/regex/**` (S3 only; not needed in S1)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l14a-s1` and branch `feat/l14a-s1`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception declared.
- [ ] **Lot 1 — Oracle cases**
  - [ ] Record groups 01a, 02a, 04a, 05a, 06, 73a with the black-box adapter.
- [ ] **Lot 2 — Lexer, parser, BEGIN literal print, budgets**
  - [ ] Native tests pass; recorded cases reproduce in-crate.
- [ ] **Lot 3 — Final validation**
  - [ ] `node tools/build.mjs` builds; narrow tests pass; size gate passes.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
