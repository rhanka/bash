# Split: jq builtins PR 1b (ordering, contains, stream builtins & cases)

## Objective
Second of three stacked PRs splitting `feat/jq-builtins-1` (<= 1,000 changed lines each, excluding `BRANCH.md`). Adds 16 builtins (`sort`, `sort_by`, `group_by`, `unique`, `unique_by`, `min`, `max`, `min_by`, `max_by`, `contains`, `inside`, `range`, `first`, `last`, `nth`, `limit`) plus `02-conv-strings-{a,b}` and `03-collections-entries-a` parity cases.

## Scope / Guardrails
- Split only; no behaviour change vs `feat/jq-builtins-1`.
- Base: `feat/jqb1-a`.
- Atomic commits <= 150 changed lines (except pure case/snapshot JSON), author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English. Zero new R4 panic sites.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/cmp.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/contains.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/stream.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dispatch.rs`
  - `test/cases/jqb1/02-conv-strings-*.json`
  - `test/cases/jqb1/03-collections-entries-a.*.json`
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
- [ ] **Lot 1 — Ordering, contains, and stream builtins (16 builtins)**
  - [ ] `builtins.rs`, `cmp.rs`, `contains.rs`, `stream.rs`, `dispatch.rs`.
- [ ] **Lot 2 — Parity cases**
  - [ ] `02-conv-strings-{a,b}.{case,snap}.json`, `03-collections-entries-a.{case,snap}.json`.
- [ ] **Lot 3 — Validation**
  - [ ] `cargo test -p sentropic-bash-kernel jq` + parity test; remove `BRANCH.md`.
