# Fix: PR #394 round-2 review (jq builtins PR 4 math)

## Objective
Fix all blocking findings from round-2 review of PR #394 (`review-394-r2.out.md`): avoid subnormal flush to `0` on `pow` with negative integer exponents (B1), match oracle `m * 2^e` overflow and underflow boundaries in `ldexp` (B2, B3), and broaden `DIVERGENCES.md` `V126`–`V128` to full divergence classes including integer-exponent accumulation order and awk `^` full-precision impact (B4, Note 1).

## Scope / Guardrails
- Scope limited to `kernel/src/num/math.rs`, `kernel/src/cmd/jq_core/eval/builtins/`, `test/cases/jqb4/`, `spec/lots/JQB.md`, and `DIVERGENCES.md`.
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
- [x] **Lot 0 — Merge & baseline reproduction**
  - [x] Merge `origin/main` into `feat/jq-builtins-4`.
  - [x] Reproduce B1–B4 via `tools/parity-record.mjs` against the oracle adapter.
- [ ] **Lot 1 — Fix B1 (`pow` subnormals) and B2/B3 (`ldexp` boundaries)**
  - [ ] Add scaled negative-integer-exponent fallback in `pow_f64` (`kernel/src/num/math.rs`).
  - [ ] Compute `m * ldexp_f64(1.0, e)` in jq `ldexp_op` (`kernel/src/cmd/jq_core/eval/builtins/math.rs`).
- [ ] **Lot 2 — Tests, parity cases, spec & divergences**
  - [ ] Add unit tests and recorded parity cases for B1, B2, and B3.
  - [ ] Broaden `DIVERGENCES.md` `V126`–`V128` (B4, Note 1) and update `spec/lots/JQB.md`.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `tools/build.mjs`, `node --test test/parity/jqb*.test.mjs`, and `tools/size-gate.mjs`.
  - [ ] Remove `BRANCH.md` in final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
