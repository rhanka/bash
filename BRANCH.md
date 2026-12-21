# Fix: Address PR #396 round-1 review findings (awk string/regex builtins)

## Objective
Fix the blocking findings from `review-396-r1.out.md` on `feat/awk-builtins-str`:
- **B1**: Make `sub`/`gsub` on a field index `>= 1` (including beyond `NF`) write back and extend the record like an assignment even with zero matches when the regex compiles cleanly.
- **B2**: Allow unary operators directly after `$` (e.g. `$-1`, `$+1`, `$!0`, `$++x`, `$--x`) via a shared `unary_expr` helper.
- **B3**: Record the astral surrogate-half rendering divergence (`V126`) and the temporary loud-failure window for unimplemented reserved builtins (`V127`) in `DIVERGENCES.md`, and move the `l14a-s6-fix/01-reserved-dispatch` exclusion into `test/parity/exclusions.json`.

## Scope / Guardrails
- Merge `origin/main` first.
- Keep changes minimal, clean-room, and compatible with stacked `feat/awk-builtins-math`.
- Zero Python; commits <= 150 changed lines (merge commits excepted), no AI attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/awk/**`
  - `test/cases/awk-str/**`
  - `test/parity/awk-str.test.mjs`
  - `test/parity/l14a-s6-fix.test.mjs`
  - `test/parity/exclusions.json`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Merge origin/main & re-add BRANCH.md**
- [ ] **Lot 1 — Fix B1 (sub/gsub field writeback on zero matches)**
- [ ] **Lot 2 — Fix B2 (unary field operand parsing, e.g. `$-1`)**
- [ ] **Lot 3 — Fix B3 (record V126/V127 in DIVERGENCES.md and exclusions.json)**
- [ ] **Lot 4 — Tests, parity snapshots, build, size-gate verification, report**
- [ ] **Lot 5 — Remove BRANCH.md and create bundle**
