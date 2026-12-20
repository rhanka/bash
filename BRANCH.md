# Perf: Shrink candidate site analysis `bc2::sites` (SZ-BC2 SH8)

## Objective
Shrink the candidate command-site analysis path (`kernel/src/fiber/bc2/sites.rs`, currently 44,815 B opt in the switched `--features bc2` twin) with zero `analyzeSites`, trace, or coverage diffs against shipped on the full S8a/S8b corpus and sweeps, keeping the default shipped core byte-identical.

## Scope / Guardrails
- Scope limited to `bc2`-gated site analysis (`kernel/src/fiber/bc2/sites.rs`) and its measurement/report.
- Zero changes to `bc2.rs`, `bc2/dispatch.rs`, `bc2/compile.rs`, or `bc2/lex.rs` (no conflict with S7b/S7c).
- Each commit <= 150 changed lines (insertions + deletions), atomic, no AI attribution.
- Zero Python; temp files under `tmp/` only; shared cargo targets only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `size-budget.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/Cargo.toml`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/compile.rs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/bc2/lex.rs`
  - `test/szbc2-sh8.test.mjs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- Note (scope/measurement): `bc2::lex` and `bc2::compile` currently reject bash constructs required by `analyzeSites` (`coproc`, `select`, `time`, prefix assignments, `&>`, `|&`, arbitrary `((...))`, extglobs, arbitrary `${...}`/`=~`, heredoc/backquote edge cases, opaque root recovery). Integrating full `Report` collection into `bc2::lex`/`bc2::compile` with zero S8a/S8b diffs exceeds the 850-line slice cap and risks S7b/S7c conflicts. This PR cuts the measured bloat in `bc2::sites` directly (`Result<T, u8>` error code, zero `KBytes` error strings, drop unused `line`/`col` tracking, table-driven lookups, reuse `quote::utf8_len` / `util::parse_u64` / `syntax::ident_*`, eliminate standalone `bump`/`peek`/`peek_at` calls) and documents the measured split/gap to the 10 KB opt target.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm default shipped baseline (`2,200,032 B` raw, `894,718 B` GNU gz-9) and switched `--features bc2` baseline (`2,280,777 B` raw, `927,579 B` Node gz-9, `bc2::sites` = `44,815 B` opt).
- [ ] **Lot 1 — Replace `Error` enum/strings and unused `line`/`col` with compact `u8` status**
  - [ ] Use `type R<T> = Result<T, u8>` internally; map once in `analyze()`.
  - [ ] Drop `line`/`col` tracking and simplify `bump`/`peek`/`peek_at`/`bump_u` (reuse `quote::utf8_len`).
- [ ] **Lot 2 — Table-driven lookups and keyword dispatch**
  - [ ] Add compact `\0`-separated `in_tab` / `tab_id` helpers.
  - [ ] Replace `matches!` byte-slice trees in `is_compound_kw`, `is_closed`, `is_cond_un`, cond ops, loop/semi checks, and `run_word`.
- [ ] **Lot 3 — Deduplicate & compact remaining hot helpers**
  - [ ] Trim redundant code in `scan_arith_inner`, `scan_param`, `scan_regex`, `scan_dq`, `heredocs`, `run`, `run_word`.
- [ ] **Lot 4 — Final validation & report**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (with and without `--features test-commands`, plus `--features bc2`).
  - [ ] Full S8a/S8b differential sweeps on rebuilt `SZBC2_CORE`, fuel invariance.
  - [ ] Verify default shipped core byte-identical; measure switched-core delta (raw, gz-9, named/twin `bc2::sites` map, R4 delta).
  - [ ] Write `tmp/REPORT.md`, remove `BRANCH.md` if needed? (Keep `BRANCH.md` as first commit per prompt instructions.)
