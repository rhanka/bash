# Split: jq builtins PR 1c (HOF, dynamic walk, tests & remaining cases)

## Objective
Third of three stacked PRs splitting `feat/jq-builtins-1` (<= 1,000 changed lines each, excluding `BRANCH.md`). Adds `update::Step` visibility, 8 builtins (`map`, `map_values`, `with_entries`, `any`, `all`, `recurse`, `paths`, `leaf_paths`), fuel-invariance/limit unit tests, and `03-collections-entries-b` and `04-hof-walk-{a,b}` parity cases. Final tree matches `origin/feat/jq-builtins-1`.

## Scope / Guardrails
- Split only; no behaviour change vs `feat/jq-builtins-1`.
- Base: `feat/jqb1-b`.
- Atomic commits <= 150 changed lines (except pure case/snapshot JSON), author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English. Zero new R4 panic sites.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/update.rs`
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/hof.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/walk.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dispatch.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/tests.rs`
  - `test/cases/jqb1/03-collections-entries-b.*.json`
  - `test/cases/jqb1/04-hof-walk-*.json`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**: none

## Feedback Loop
- None yet.

## Plan / Todo
- [x] **Lot 0 — Branch setup**
  - [x] `BRANCH.md`.
- [ ] **Lot 1 — HOF, dynamic walk builtins & tests (8 builtins)**
  - [ ] `update.rs`, `builtins.rs`, `hof.rs`, `walk.rs`, `dispatch.rs`, `tests.rs`.
- [ ] **Lot 2 — Remaining parity cases**
  - [ ] `03-collections-entries-b`, `04-hof-walk-{a,b}` cases and snapshots.
- [ ] **Lot 3 — Validation**
  - [ ] `cargo test -p sentropic-bash-kernel jq`, `node tools/build.mjs`, parity tests, size/R4 delta, tree equality vs `origin/feat/jq-builtins-1`; remove `BRANCH.md`.
