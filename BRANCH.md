# Feat: AWK sprintf and math builtins (slice 4)

## Objective
Implement AWK `sprintf` (reusing the existing `format_awk_printf` formatter) and math builtins (`int`, `sqrt`, `exp`, `log`, `sin`, `cos`, `atan2`, `rand`, `srand`) matching `just-bash 3.6.0` observable semantics, removing them from the loud-failure stub list added by slice 3.

## Scope / Guardrails
- Scope limited to AWK builtins, state RNG fields, unit tests, parity cases, parity test runner updates, and divergence record.
- No Python, no Docker, no `/tmp` writes, no AI/agent attribution.
- Reuse existing `format_awk_printf`, `fmt_printf`, `ln_f64`, `exp_f64`, `f64_floor`, `push_rev_args`.
- Do not edit `size-budget.json` or `.track/`.
- Keep every commit <= 150 changed lines and PR <= 1,000 changed lines excluding `BRANCH.md`.
- Keep all size-gate rule counts (`r1`, `r3`, `r4`, `r5`, `r6`, `r10`) within `size-budget.json` ceilings.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk/builtins.rs`
  - `kernel/src/cmd/awk/eval.rs`
  - `kernel/src/cmd/awk/mod.rs`
  - `DIVERGENCES.md`
  - `test/cases/awk-math/**`
  - `test/parity/awk-math.test.mjs`
  - `test/parity/l14a-s6-fix.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.track/**`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/format/printf.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle probes**
  - [x] Create `tmp/lane-clone` with shared cargo target links.
  - [x] Run black-box oracle probes on `sprintf` and math builtins.
- [ ] **Lot 1 — Math and PRNG helpers**
  - [ ] Add `log_f64`, `sin_f64`, `cos_f64`, `atan2_f64`, and deterministic `rng_next` / `rng_seed`.
  - [ ] Add `rng_state` and `rng_seed` to AWK `State`.
- [ ] **Lot 2 — Implement `sprintf` and math builtins**
  - [ ] Wire `B_SPRINTF`, `B_INT`, `B_SQRT`, `B_EXP`, `B_LOG`, `B_SIN`, `B_COS`, `B_ATAN2`, `B_RAND`, `B_SRAND` in `builtins.rs`.
  - [ ] Remove these names from `is_stub_builtin`.
  - [ ] Pass all `pcount` evaluated arguments to `fmt_printf` for `sprintf`.
- [ ] **Lot 3 — Tests, oracle parity, and divergences**
  - [ ] Update `kernel/src/cmd/awk/mod.rs` unit tests.
  - [ ] Add `test/cases/awk-math/*.case.json`, record snapshots via oracle, add `test/parity/awk-math.test.mjs`.
  - [ ] Remove temporary `S-awk-str-1` exclusion in `test/parity/l14a-s6-fix.test.mjs`.
  - [ ] Record `V126` in `DIVERGENCES.md` for deterministic `rand()` / `srand()`.
- [ ] **Lot 4 — Final validation & bundle**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node tools/run-tests.mjs parity`, and `tools/size-gate.mjs`.
  - [ ] Remove `BRANCH.md` in last commit, write `tmp/lane.bundle` and `tmp/REPORT.md`.
