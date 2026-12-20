# feat(szbc2): feed fiber/sites.rs from the bc2 compiler (S8a)

## Objective
Feed `kernel/src/fiber/sites.rs` from the candidate `bc2` compiler instead of
`Ast::parse_analysis` behind `--features bc2`, keeping the default shipped
release byte-identical. Compare `analyzeSites`, trace and coverage outputs
between shipped and candidate on the full corpus.

## Scope / Guardrails
- Lot: SZ-BC2 slice S8a (`spec/lots/SZ-BC2.md` §6.2), cap 900 changed lines.
- Default release (`dist/js/kernel/kernel.core.wasm`) must stay byte-identical.
- Keep edits to shared `bc2` files minimal and append-only; new logic lives in
  `kernel/src/fiber/bc2/sites.rs`.
- No AI/agent attribution, zero Python, no `/tmp`, shared cargo target only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/sites.rs`
  - `kernel/src/fiber/bc2/lex.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `test/szbc2-s8a.test.mjs`
  - `test/cases/szbc2-s8a/**`
  - `test/parity/szbc2-s8a.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare `BRxx-EXn` in `## Feedback Loop` before touching any forbidden or
    conditional path, with reason, impact and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/szbc2-s8a`, base `485440591d`, shared target links.
- [ ] **Lot 1 — Feed `fiber/sites.rs` from `bc2` compiler**
  - [ ] Add `kernel/src/fiber/bc2/sites.rs` fed from `bc2::Pool` / `bc2::lex` / `bc2::compile` (no `Ast::parse_analysis` under `bc2`).
  - [ ] Gate `Report::analyze` in `kernel/src/fiber/sites.rs` behind `cfg(feature = "bc2")`.
- [ ] **Lot 2 — Differential comparison & parity**
  - [ ] Add `test/szbc2-s8a.test.mjs` comparing `analyzeSites`, trace and coverage between shipped and candidate on the full corpus.
  - [ ] Record oracle snapshots if new cases are added.
- [ ] **Lot 3 — Validation & bundle**
  - [ ] Verify `cargo test --lib` (default, `test-commands`, `bc2`), `node tools/build.mjs`, size delta, R4 delta, and write `tmp/lane.bundle` + `tmp/REPORT.md`.
