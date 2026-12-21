# Refactor: Switch Report::analyze to bc2::sites (SZ-BC2 SH8e)

## Objective
Switch `Report::analyze` under `--features bc2` to `bc2::sites::analyze` so `fiber::syntax` parser/lexer/word/arith/cond code becomes unreachable under `bc2`, while keeping the default (`bc2` off) core byte-identical. Prove identical analysis output across the full corpus, report any work-count differences explicitly, and verify via the exact WASM call graph and raw/gzip size deltas.

## Scope / Guardrails
- Scope limited to `sites.rs`, `bc2/sites.rs`, `syntax.rs`, and SH8/SH8e differential tests.
- Work in `tmp/lane-clone`; deliver bundle `tmp/lane.bundle` for `refs/heads/feat/szbc2-sh8e`.
- Atomic commits <= 150 changed lines; no AI attribution.
- Zero Python. All new text in English.
- Default core (`bc2` off) stays byte-identical.
- No edits to `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/bc2/sites.rs`
  - `kernel/src/fiber/syntax.rs`
  - `test/szbc2-sh8.test.mjs`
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
- [x] **Lot 0 — Baseline & constraints**
  - [x] Create `tmp/lane-clone` with shared cargo target symlinks and capture baseline default and `bc2` builds.
- [ ] **Lot 1 — Switch `Report::analyze` to `bc2::sites`**
  - [ ] Gate `Report::analyze` under `#[cfg(feature = "bc2")]` to `bc2::sites::analyze`.
  - [ ] Gate dead walker/analysis parser code under `#[cfg(any(test, not(feature = "bc2")))]`.
  - [ ] Audit/bound any work-charging issues in `bc2::sites` if discovered on corpus.
- [ ] **Lot 2 — Verification & Differential Tests**
  - [ ] Prove identical `analyzeSites` report output across the full corpus and report every work-count difference with cause.
  - [ ] Prove `fiber::syntax` parser/lexer/word/arith/cond unreachable under `bc2` via exact WASM call graph.
  - [ ] Verify default core byte-identical, `cargo test`, `node tools/build.mjs`, and `szbc2` node/parity suites.
- [ ] **Lot 3 — Finalize**
  - [ ] Verify attribution guard, remove `BRANCH.md` in last commit, create and verify `tmp/lane.bundle`, write `tmp/REPORT.md`, remove `tmp/lane-clone`.
