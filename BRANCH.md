# Fix: PR #394 round-3 review (jq builtins PR 4 pow accuracy)

## Objective
Resolve blocking finding B1 from round-3 review of PR #394 (`review-394-r3.out.md`): replace the single-`f64` binary-exponentiation / `ln_f64` / `exp_f64` path in `kernel/src/num/math.rs` with compact `no_std` double-double arithmetic so `pow` with large exponents and bases near `1` (and integer exponents with inexact bases) matches the oracle to within 1 ulp instead of drifting by up to `1e8` ulp and flipping `==` comparisons. Update `DIVERGENCES.md` `V126`–`V128` and `spec/lots/JQB.md` to match the measured behaviour.

## Scope / Guardrails
- Scope limited to `kernel/src/num/math.rs`, `kernel/src/cmd/jq_core/eval/builtins/tests.rs`, `test/cases/jqb4/`, `spec/lots/JQB.md`, and `DIVERGENCES.md`.
- Commits inside `tmp/lane-clone`, <= 150 changed lines each (merge commits excepted), no AI/agent attribution.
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
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Confirm `origin/main` is already merged into `feat/jq-builtins-4`.
  - [x] Reproduce round-3 B1 via `tools/parity-record.mjs` and confirm root cause.
- [ ] **Lot 1 — Double-double math helpers**
  - [ ] Add compact double-double arithmetic, `dd_ln_parts`, and `dd_exp` in `kernel/src/num/math.rs` and route `ln_f64`, `exp_f64`, `log2_f64` through them.
  - [ ] Route `pow_f64` and `exp2_frac` through double-double helpers and remove `pow_neg_scaled`.
- [ ] **Lot 2 — Tests, parity cases, spec & divergences**
  - [ ] Add unit test and recorded parity case for round-3 B1 probes and near-1 fractional/integer cases.
  - [ ] Update `DIVERGENCES.md` `V126`–`V128` and `spec/lots/JQB.md` to match measured outputs.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `tools/build.mjs`, `node --test test/parity/jqb*.test.mjs`, and `tools/size-gate.mjs` rule counts.
  - [ ] Re-run round-1/2/3 probes against the built kernel.
  - [ ] Remove `BRANCH.md` in final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
