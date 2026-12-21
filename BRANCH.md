# Fix: PR #388 round-1 review findings for jq PR 3

## Objective
Resolve the two blocking findings from PR #388 round-1 review (`review-388-r1.out.md`):
- **B1**: Make `pick` error with `Cannot index array with string` / `Cannot index object with number`
  on mixed-type container paths (matching `just-bash` 3.6.0 byte for byte instead of silently
  dropping previously picked paths).
- **B2**: Record the oracle quirk for positive non-integer numeric literal indices in `pick` as
  `V125` in `DIVERGENCES.md` and document it in `spec/lots/JQB.md`.

## Scope / Guardrails
- Merge `origin/main` first; work in `tmp/lane-clone` on `feat/jq-builtins-3`.
- Atomic commits <= 150 changed lines (merge commits excepted), no AI/agent attribution.
- Zero Python. All new text in English.
- Keep `r1`, `r3`, `r4`, `r5`, `r6`, `r10` within `size-budget.json` ceilings without editing
  `size-budget.json`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `test/parity/jqb3.test.mjs`
  - `test/cases/jqb3/**`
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
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- B1: fixed in `kernel/src/cmd/jq_core/eval/builtins/pick.rs` (`ensure_box`).
- B2: recorded as `V125` in `DIVERGENCES.md` (`upstream-defect`: oracle exits 126 with
  `query array index limit exceeded (1000000)` on positive non-integer literal indices).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & merge**
  - [x] Merge `origin/main` into `feat/jq-builtins-3`.
  - [x] Re-add `BRANCH.md` with scope boundaries.
- [ ] **Lot 1 — Fix B1 and document B2**
  - [ ] Fix `ensure_box` in `pick.rs` for mixed-type paths.
  - [ ] Record `V125` in `DIVERGENCES.md` and update `spec/lots/JQB.md`.
- [ ] **Lot 2 — Tests & oracle snapshots**
  - [ ] Add B1/B2 unit assertions in `kernel/src/cmd/jq_core/eval/builtins/tests.rs`.
  - [ ] Add B1 parity cases in `test/cases/jqb3/04-walk-pick.case.json` and re-record snapshot.
- [ ] **Lot 3 — Final validation**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node --test`, and
        `tools/size-gate.mjs` (`namedBuild`).
  - [ ] Remove `BRANCH.md`, write `tmp/REPORT-fix.md`, create and verify `tmp/lane.bundle`.
