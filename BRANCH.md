# Feature: jq builtins PR 4 (math & IEEE-754 classification)

## Objective
Implement the 12 PR 4 jq builtins from `spec/lots/JQB.md` (`floor`, `sqrt`, `pow`, `log`, `infinite`, `nan`, `isinfinite`, `isnan`, `isnormal`, `frexp`, `ldexp`, `significand`) matching `just-bash` 3.6.0 via black-box oracle snapshots, sharing `libm`-free `f64` math helpers with `awk`.

## Scope / Guardrails
- Scope limited to `kernel/src/num/`, `kernel/src/cmd/awk/eval.rs`, `kernel/src/cmd/jq_core/`, `test/cases/jqb4/`, `test/parity/jqb4.test.mjs`, `spec/lots/JQB.md`, and `DIVERGENCES.md`.
- Commits inside `tmp/lane-clone`, <= 150 changed lines each, no AI/agent attribution.
- Zero Python. All new text in English.
- Release builds only with shared cargo target.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/num/mod.rs`
  - `kernel/src/num/math.rs`
  - `kernel/src/cmd/awk/eval.rs`
  - `kernel/src/cmd/jq_core/**`
  - `test/cases/jqb4/**`
  - `test/parity/jqb4.test.mjs`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRjqb4-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Create `tmp/lane-clone` on `feat/jq-builtins-4` and link shared cargo target.
  - [ ] Measure baseline release build gzip and size-gate rule counts.
- [ ] **Lot 1 — Shared `f64` math helpers**
  - [ ] Move `ln_f64`, `exp_f64`, `pow_f64` from `awk/eval.rs` into `kernel/src/num/math.rs`, add `log2_f64` and `ldexp_f64`.
- [ ] **Lot 2 — PR 4 jq builtins**
  - [ ] Implement and dispatch all 12 builtins in `kernel/src/cmd/jq_core/eval/builtins/math.rs`.
- [ ] **Lot 3 — Tests & parity**
  - [ ] Add unit tests (fuel invariance, limits, subnormal/nonfinite accuracy).
  - [ ] Add `test/cases/jqb4/*.{case,snap}.json` and `test/parity/jqb4.test.mjs`.
- [ ] **Lot 4 — Verification & docs**
  - [ ] Update `spec/lots/JQB.md` and `DIVERGENCES.md` (if needed).
  - [ ] Verify cargo tests, `tools/build.mjs`, `node --test`, `tools/size-gate.mjs`, attribution check.
  - [ ] Remove `BRANCH.md` in final commit and export `tmp/lane.bundle`.
