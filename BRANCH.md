# Fix: PR #383 review findings in bc2::sites (SZ-BC2 SH8e)

## Objective
Fix both blocking findings from round-1 review of PR #383 (`review-383-r1.out.md`):
1. Report divergence on invalid/nested parameter expansions (`BadSubstitution`, `LengthSliceError`, `!`-indirection, invalid tails, and exact operator-word spans).
2. Quadratic CPU time and over-budget work accounting in the bracket scan caches of `scan_param` and `scan_regex`.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/bc2/sites.rs` and its tests (`test/szbc2-sh8e.test.mjs`).
- Work in `tmp/lane-clone`; deliver bundle `tmp/lane.bundle` for `refs/heads/feat/szbc2-sh8e`.
- Atomic commits <= 150 changed lines; no AI attribution.
- Zero Python. All new text in English.
- Default core (`bc2` off) stays byte-identical.
- No edits to `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `test/szbc2-sh8e.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Confirm `origin/main` already merged; reproduce findings 1 and 2 vs shipped default core.
- [ ] **Lot 1 — Fix finding 1 (nested/invalid parameter expansion parity)**
  - [ ] Match `scan_param` head/tail validation and operator-word opaque spans to `syntax/word.rs` + `sites.rs`.
  - [ ] Add unit and differential tests.
- [ ] **Lot 2 — Fix finding 2 (linear bracket scan in `scan_param` / `scan_regex`)**
  - [ ] Replace quadratic bracket cache/charge with O(N) backward close-index helper and monotonic `has_opq` cursor.
  - [ ] Add unit and differential linearity tests.
- [ ] **Lot 3 — Verify & finalize**
  - [ ] Run `cargo test`, `node tools/build.mjs`, size/R4 check, and `szbc2` node/parity suites.
  - [ ] Remove `BRANCH.md` in last commit, create/verify `tmp/lane.bundle`, write `tmp/REPORT-fix.md`, remove `tmp/lane-clone`.
