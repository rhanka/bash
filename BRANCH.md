# refactor(bc2): migrate remaining Ast::parse callers to bc2 front end (SH8d)

## Objective
Migrate the 5 `Ast::parse` callers that keep `fiber::syntax` linked under `--features bc2`
(`bc2/compile.rs:915`, `bc2/traps.rs:134`, `alias.rs:238`, `compgen.rs:347,353`, `program.rs:178`)
to the `bc2` front end with identical observable behavior, leaving default core (`bc2` off)
byte-identical and `Report::analyze` delegation unchanged.

## Scope / Guardrails
- Scope limited to the 5 callers above, minimal `bc2` helpers, and differential tests.
- Worktree: `tmp/szbc2-sh8d`; commits made in `tmp/lane-clone` and delivered as `tmp/lane.bundle`.
- Atomic commits <= 150 changed lines each, PR <= 1,000 changed lines excluding `BRANCH.md`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.
- Zero `unsafe` outside `kernel/src/mem` and `kernel/src/glue`.
- Do not edit `size-budget.json`, `.track/**`, or `Report::analyze` delegation.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/program.rs`
  - `kernel/src/fiber/compgen.rs`
  - `kernel/src/fiber/alias.rs`
  - `kernel/src/fiber/bc2/traps.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/alias.rs`
  - `kernel/src/fiber/bc2/alias_unit.rs`
  - `kernel/src/fiber/bc2.rs`
  - `test/szbc2-sh8d.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
  - `kernel/src/fiber/sites.rs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/syntax.rs`
- **Exception process**:
  - Declare exception ID `BR-SH8D-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone into `tmp/lane-clone`, link shared targets, measure baseline default and `--features bc2` cores and call graph.
- [ ] **Lot 1 — Migrate the 5 `Ast::parse` callers (one per commit)**
  - [ ] `bc2/compile.rs:915` (`Front::front_admits`)
  - [ ] `bc2/traps.rs:134` (`bc_trap_diag`)
  - [ ] `alias.rs:238` (`value_shape`)
  - [ ] `compgen.rs:347,353` (`compgen_ast_parse`, `compgen_parse_piece`)
  - [ ] `program.rs:178` (`parse_and_enter_kind`)
- [ ] **Lot 2 — Differential tests & WASM call-graph / size audit**
  - [ ] Add `test/szbc2-sh8d.test.mjs` covering migrated callers against shipped and corpus.
  - [ ] Re-run call graph on `--features bc2` twin and report raw/gzip deltas.
- [ ] **Lot 3 — Final validation**
  - [ ] Run kernel tests (default and `--features bc2`), `node tools/build.mjs` (byte-identical default), szbc2 node & parity suites.
  - [ ] Remove `BRANCH.md` in last commit, create & verify `tmp/lane.bundle`, write `tmp/REPORT.md`, remove `tmp/lane-clone`.
