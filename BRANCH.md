# Slice A5: R3/R4 sweep outside fiber

## Objective
Remove `core::fmt` write paths and panic sites in non-test, non-fiber code; shrink `dist/kernel/kernel.core.wasm`; behavior unchanged, all tests green.

## Scope / Guardrails
- Scope limited to `kernel/src/**` outside `kernel/src/fiber/**` (R3/R4 per spec/lots/SZ.md §7), plus `BRANCH.md` and `tmp/REPORT.md`.
- Make-only workflow; branch work in worktree `tmp/sz-a5`, branch `perf/sz-a5`, from `main`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero recursion; no unsafe; no new crate. No Python, no Docker. Never write under `/tmp`.
- Never read `tmp/refs/` or `tmp/bench-engines/`.
- Verification limited to `cargo test --manifest-path kernel/Cargo.toml --lib <module>` for touched modules plus `test/snapshot.test.mjs`; no full `make check`, no benchmark. `CARGO_BUILD_JOBS=4`, one cargo build at a time. Stop at first 429. Git read-only. `cargo clean` at end.
- Never-grow: any edit that raises gzip-9 is reverted.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/**` excluding `kernel/src/fiber/**`
  - `BRANCH.md`
  - `tmp/REPORT.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/fiber/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `size-budget.json`
  - `tools/**`
  - `spec/**`
- **Exception process**:
  - Declare exception ID `BR81-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- (No exceptions declared: BR81-EX none. `kernel/src/bindings/kernel.rs` is generated; it is not hand-edited.)

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-a5`, branch `perf/sz-a5`, spec §5/§7 read.
  - [x] Confirm scope boundaries and declare BR81-EX exceptions (none).
  - [x] Baseline `make build` + raw/gzip/Location/fmt counts.
- [x] **Lot 1 — R3 outside fiber**
  - [x] Replace `write!`/`format_args!`/`{:?}`/`Debug` with byte writers and `num` helpers; keep error text byte-identical.
  - [x] Lot gate: `cargo test` for touched modules + `test/snapshot.test.mjs`; rebuild and re-measure; revert any gzip growth.
- [x] **Lot 2 — R4 outside fiber**
  - [x] Replace `unwrap`/`expect`/`assert!`/`panic!`/`unreachable!` and panicking index/slice with checked fallbacks; `debug_assert` kept.
  - [x] Lot gate: `cargo test` for touched modules + `test/snapshot.test.mjs`; rebuild and re-measure; revert any gzip growth.
- [x] **Lot 3 — Final validation**
  - [x] Final measure (raw/gzip/Location/fmt), `tmp/REPORT.md` (15 lines max, English), `cargo clean`.
  - [x] PR body = this `BRANCH.md`; CI green on the PR.
  - [x] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
