# Fix: PR #388 round-2 review findings (JQB PR 3)

## Objective
Fix all four blocking findings (B1–B4) from the PR #388 round-2 review (`review-388-r2.out.md`) against just-bash 3.6.0 and update docs/tests accordingly.

## Scope / Guardrails
- Scope limited to `jq_core` JQB PR 3 builtins, their tests, parity cases/snapshots, and JQB/divergence docs.
- Work in `tmp/lane-clone` on `feat/jq-builtins-3`; merge `origin/main` first; no push; no AI attribution.
- Commits <= 150 changed lines (merge commits excepted), PR <= 1,000 changed lines excluding `BRANCH.md`.
- Zero Python. All new text in English. Shared cargo target only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/builtins/helpers.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/pick.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/walk_op.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/loops.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/tests.rs`
  - `test/cases/jqb3/**`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths**:
  - None.

## Feedback Loop
- Re-probed B1–B4 against just-bash 3.6.0 oracle adapter and host jq 1.8.1.
- B1: `combinations(n)` takes only first output of `n`; empty `n` errors on array input (returns empty on non-array input).
- B2: `pick(.)` returns input (copy-on-write on mutation); `pick(empty)` returns `null`.
- B3: `walk(f)` evaluates `f` bottom-up on nested scalars so errors propagate, discarding the return value to match just-bash 3.6.0.
- B4: oracle does not treat numbers as falsy (`while(.; .)` loops on `0`/`1`); verifying `"a"+1` / `[]+1` behavior on both engines.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Merge origin/main & baseline**
  - [x] Merge `origin/main` into `feat/jq-builtins-3`.
  - [x] Re-add `BRANCH.md`.
- [ ] **Lot 1 — Fix B1, B2, B3 and verify B4**
  - [ ] Fix `combinations_op` in `helpers.rs`.
  - [ ] Fix `pick_op` in `pick.rs`.
  - [ ] Fix `walk_op` in `walk_op.rs`.
  - [ ] Verify B4 on sentropic engine and update `spec/lots/JQB.md` / `DIVERGENCES.md`.
- [ ] **Lot 2 — Tests & parity snapshots**
  - [ ] Add unit checks for B1–B4 in `builtins/tests.rs`.
  - [ ] Fold parity cases into `test/cases/jqb3/` and re-record snapshots.
- [ ] **Lot 3 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node --test test/parity/jqb*.test.mjs test/parity/l15a1-s10.test.mjs`, size-gate rule counts.
  - [ ] Remove `BRANCH.md`, write bundle and `tmp/REPORT-fix.md`, delete `tmp/lane-clone`.
