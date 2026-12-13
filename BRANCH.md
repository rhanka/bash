# Feat: L14a S2 — AWK scalar expressions, coercion, assignment, print & OFMT

## Objective
Slice S2 of lot L14a (AWK core): scalar expressions, tuples, lvalues, numeric/string coercion, assignments, increments, `print` arguments, `OFMT`/`OFS`/`ORS`, and output staging, plus R1 review fixes (`CONVFMT` uninitialized, `NaN` arithmetic coercion to `0`, `exp_f64` overflow boundary). Test-only on the shipping path (`kernel/src/cmd/awk/`); no command registration until S4.

## Scope / Guardrails
- Scope limited to slice S2 of `spec/lots/L14a.md` (groups 02b, 03, 07a, 08–10, 11a, 12a, 42a) and the sections it cites (§§2, 4.1, 5.2, 5.4, 5.8, 5.9, 6.1, 7).
- Branch work in worktree `tmp/l14a-s2` (commits in `tmp/lane-clone`); no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk/**`
  - `kernel/src/cmd/mod.rs` (temporary test-module declaration only)
  - `kernel/tests/awk*`
  - `test/l14a*.test.mjs`
  - `test/parity/l14a*.test.mjs`
  - `test/cases/l14a-s2/**`
  - `BRANCH.md`
  - `tmp/REPORT-fix-r1.md` (git-ignored, not committed)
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
  - `kernel/src/limits.rs`
  - `kernel/src/regex/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm `feat/l14a-s2` and scope boundaries.
- [x] **Lot 1 — Oracle cases**: record groups 02b, 03, 07a, 08–10, 11a, 12a, 42a.
- [x] **Lot 2 — Lexer, Pratt parser, iterative evaluator, OFMT**: initial implementation.
- [ ] **Lot 3 — R1 fixes & validation**: record new oracle steps, fix `CONVFMT`, `NaN` in `apply_arith`, and `exp_f64` overflow, then verify build, tests, and size gates.
