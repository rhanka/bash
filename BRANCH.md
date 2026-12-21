# Fix: PR #394 round-1 review (jq builtins PR 4 math)

## Objective
Fix all blocking findings from round-1 review of PR #394 (`review-394-r1.out.md`): return `NaN` from `significand` on `0`/`-0` and non-finite inputs, document 1–2 ulp `no_std` vs host JS `Math` divergences in `DIVERGENCES.md`, and correct `spec/lots/JQB.md`.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/jq_core/eval/builtins/`, `test/cases/jqb4/`, `spec/lots/JQB.md`, and `DIVERGENCES.md`.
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
  - [x] Reproduce B1–B5 via `tools/parity-record.mjs` against the oracle adapter.
- [ ] **Lot 1 — Fix `significand` semantics (B1, B2)**
  - [ ] Return `f64::NAN` on `0`/`-0` and non-finite inputs in `significand_val`.
  - [ ] Add unit tests and parity cases for B1–B5.
- [ ] **Lot 2 — Spec & divergences (B3–B6)**
  - [ ] Correct `spec/lots/JQB.md` on `significand` semantics.
  - [ ] Record `log`/`pow`/`ldexp` ulp divergences in `DIVERGENCES.md`.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `tools/build.mjs`, `node --test`, `tools/size-gate.mjs`.
  - [ ] Remove `BRANCH.md` in final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
