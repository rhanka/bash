# Split: jq builtins PR 1a (spec, core infra, simple & conversion builtins)

## Objective
First of three stacked PRs splitting `feat/jq-builtins-1` (<= 1,000 changed lines each, excluding `BRANCH.md`). Adds `spec/lots/JQB.md`, builtin dispatch infrastructure, 33 core builtins (`type`/predicates, inspection, conversions, strings, `flatten`, `add`, `to_entries`/`from_entries`), the `jqb1` parity runner, and `01-types-inspect-{a,b}` parity cases.

## Scope / Guardrails
- Split only; no behaviour change vs `feat/jq-builtins-1`.
- Base: `8fe292e1f0` (merge-base of `origin/main` and `origin/feat/jq-builtins-1`).
- Atomic commits <= 150 changed lines (except pure case/snapshot JSON), author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English. Zero new R4 panic sites.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval.rs`
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/simple.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/conv.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dispatch.rs`
  - `spec/lots/JQB.md`
  - `test/cases/jqb1/01-types-inspect-*.json`
  - `test/parity/jqb1.test.mjs`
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
- [x] **Lot 0 — Spec & wiring**
  - [x] `BRANCH.md`, `spec/lots/JQB.md`, `eval.rs` hook.
- [ ] **Lot 1 — Core builtins & dispatch (33 builtins)**
  - [ ] `builtins.rs`, `simple.rs`, `conv.rs`, `dispatch.rs`.
- [ ] **Lot 2 — Parity runner & types/inspect cases**
  - [ ] `test/parity/jqb1.test.mjs`, `01-types-inspect-{a,b}.{case,snap}.json`.
- [ ] **Lot 3 — Validation**
  - [ ] `cargo test -p sentropic-bash-kernel jq` + parity test; remove `BRANCH.md`.
