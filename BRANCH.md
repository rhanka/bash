# Fix: SZ-BC2 slice SH8c — round-1 review B1 work-meter gaps

## Objective
Fix blocking finding B1 from PR #378 round-1 review (`review-378-r1.out.md`): charge the
unbounded `pos`-advancing loops in `kernel/src/fiber/bc2/sites.rs` per 32-byte checkpoint,
audit every remaining `pos`-advancing loop in that file for the same gap, and extend
`bc2_sites_work_scales_per_32_bytes` to assert linear work scaling.

## Scope / Guardrails
- Work in `tmp/lane-clone` on branch `feat/szbc2-sh8c` (after merging `origin/main`).
- Commits <= 150 changed lines; atomic; no AI/agent attribution.
- Zero Python. All new text in English.
- Default core wasm stays byte-identical (`bc2` feature off).
- Do not modify `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `BRANCH.md`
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
  - Declare exception ID `BR-SH8c-R1-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Sync & baseline**
  - [ ] Merge `origin/main` into `feat/szbc2-sh8c`.
  - [ ] Measure baseline wasm gzip size and R4 panic-site count.
- [ ] **Lot 1 — Charge unbounded loops in `bc2::sites`**
  - [ ] Charge `scan_param` loops (name, bracket, operand, single-quote sub-loop).
  - [ ] Charge `scan_arith_inner` loops (quoted subscript, number literal, `#`-base digits).
  - [ ] Charge `scan_var`, `scan_regex` (bracket, single-quote), `scan_word` (bracket, `skip_bal`), `run_op` (`skip_bal`), and `run_word` loop-var loops.
  - [ ] Extend `bc2_sites_work_scales_per_32_bytes` with linear-scaling assertions.
- [ ] **Lot N — Final validation**
  - [ ] Verify default and `bc2` kernel tests, `node tools/build.mjs`, and `szbc2` node suites.
  - [ ] Remove `BRANCH.md` in the final commit and write `tmp/lane.bundle`.
