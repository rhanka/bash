# Feature: awk string and regex builtins

## Objective
Implement the 10 awk string and regex builtins (`length`, `substr`, `index`, `split`, `match`, `sub`, `gsub`, `gensub`, `tolower`, `toupper`) matching `just-bash 3.6.0` oracle semantics, reusing the kernel regex engine and work metering, and make still-unimplemented builtins (`sprintf`, math) fail loudly instead of returning empty.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/awk/**`, `test/cases/awk-str/**`, `test/parity/awk-str.test.mjs`, and `test/parity/l14a-s6-fix.test.mjs`.
- Commits made in `tmp/lane-clone` on `feat/awk-builtins-str`; each commit <= 150 changed lines; no AI/agent attribution.
- Zero Python. All new text in English. Never use the word `unsafe` in kernel files outside `kernel/src/mem` and `kernel/src/glue`.
- Do not edit `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk/**`
  - `test/cases/awk-str/**`
  - `test/parity/awk-str.test.mjs`
  - `test/parity/l14a-s6-fix.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.track/**`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**: none.

## Feedback Loop
- `l14a-s6-fix/01-reserved-dispatch` step 1 calls `sprintf("%s", "")` which now fails loudly until slice 4 (`feat/awk-builtins-sprintf-math`); handled locally in `test/parity/l14a-s6-fix.test.mjs`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
- [ ] **Lot 1 — String/regex builtin helpers (`kernel/src/cmd/awk/builtins.rs`)**
- [ ] **Lot 2 — Dispatch wiring & loud stub errors (`kernel/src/cmd/awk/eval.rs`, `mod.rs`)**
- [ ] **Lot 3 — Unit tests & oracle parity cases (`test/cases/awk-str/**`, `test/parity/**`)**
- [ ] **Lot 4 — Build, test, size-gate, bundle, remove `BRANCH.md`**
