# Feat: SZ-BC2 slice SH8c — command-site scanner work accounting analysis

## Objective
Evaluate and implement compact command-site analysis over `bc2` without referencing
`fiber::syntax` where exact site and work-accounting parity can be preserved, while
keeping the default shipped core byte-identical and measuring whether `fiber::syntax`
remains linked under `--features bc2`.

## Scope / Guardrails
- Work only in `tmp/lane-clone` (branch `feat/szbc2-sh8c`, base `b8ca9370`).
- Commits <= 150 changed lines; PR <= 1,000 changed lines excluding `BRANCH.md`.
- No AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Do not modify `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/syntax.rs`
  - `test/szbc2-sh8.test.mjs`
  - `test/szbc2-sh8c.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/bc2/lex.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/traps.rs`
  - `kernel/src/fiber/alias.rs`
  - `kernel/src/fiber/compgen.rs`
  - `kernel/src/fiber/program.rs`
- **Exception process**:
  - Declare exception ID `BR-SH8c-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & call-graph audit**
  - [ ] Measure default shipped core, `--features bc2` base core, and `bc2::sites` probe core.
  - [ ] Map every caller keeping `fiber::syntax` linked under `--features bc2`.
- [ ] **Lot 1 — Command-site scanner work accounting**
  - [ ] Replace per-byte charging in `bc2::sites` with 32-byte checkpoints matching shipped lexer scaling.
  - [ ] Add differential work-parity tests and verify exact analysis output across the 9,469-script corpus.
- [ ] **Lot N — Final validation**
  - [ ] Verify default core byte-identical, run kernel + node/szbc2 tests, write `tmp/REPORT.md`.
  - [ ] Remove `BRANCH.md` in the last commit before bundling.
