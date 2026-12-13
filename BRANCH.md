# Feat: L14a S4 — AWK command registration, CLI, metered VFS, and typed limits

## Objective
Slice S4 of lot L14a (AWK core): register the `awk` command (`kernel/src/cmd/awk.rs`), implement CLI option parsing (`-F`, `-v`, `--help`), stdin/VFS operand streaming with shared `VfsAccess::read_all_metered`, typed limit diagnostics (`Fail::RawLimit`, parser/record/field/input/format/regex limits), activate S1–S4 parity replay, and verify `M4_awk`.

## Scope / Guardrails
- Scope limited to slice S4 of `spec/lots/L14a.md` (groups `19`, `24–28`, `29a`, `30`, `31a`, `32`, `41a`, `51a`, `68a`, `69a`, `73b`) and the sections it cites (§§2–5, 6–9).
- Branch work in worktree `tmp/l14a-s4` (commits in `tmp/lane-clone`); no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `kernel/tests/awk*`
  - `test/l14a*.test.mjs`
  - `test/parity/l14a*.test.mjs`
  - `test/cases/l14a-s4/**`
  - `test/l2.test.mjs`, `test/l1b-exec.test.mjs`, `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs` (command registry/coverage assertions)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Conditional Paths (declared `BR14a-EXn` exceptions below)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/fs.rs`
  - `kernel/src/fiber.rs`
  - `kernel/src/format/printf.rs`
  - `kernel/src/cmd/support/mod.rs`

## Feedback Loop
- `BR14a-EX1` (`kernel/src/cmd/mod.rs`): Remove temporary `mod awk;` declaration, update `COVERAGE_FEATURES.len()` assertion (`334 -> 336`), add opt-in `VfsAccess::read_all_metered` (§4.2) and `CmdFrame::release` default no-op for cancellation cleanup. Affected callers: `read_all` callers keep unchanged contract; `CmdFrame` impls inherit no-op `release`. Rollback: revert `cmd/mod.rs` hunk.
- `BR14a-EX2` (`kernel/src/fs.rs`): Add `lazy_budget_routed` / `commit_lazy_routed` helpers for metered chunked lazy body publication (§4.2). Affected callers: `materialize_routed` shares commit helper with unchanged semantics. Rollback: revert `fs.rs` hunk.
- `BR14a-EX3` (`kernel/src/fiber.rs`): Add `Fail::RawLimit { text, limit }` so AWK runtime limit diagnostics emit without the automatic `"bash: "` prefix (§5.8), and call `frame.release()` on `Fiber::finish`. Affected callers: existing `Fail::CmdLimit` callers unchanged. Rollback: revert `fiber.rs` hunk.
- `BR14a-EX4` (`kernel/src/format/printf.rs`): Outline/deduplicate `format_awk_printf` helpers (`push_awk_bytes`, `awk_str`, `strip_awk_g_zeros`, `finish_awk_num`, `map_awk_float_err`) to cut code size and R6 footprint without behaviour change. Affected callers: `awk` `OFMT` formatting. Rollback: revert `format/printf.rs` hunk.
- `BR14a-EX5` (`kernel/src/cmd/support/mod.rs`): Expose shared `build_limit` helper for `Fail::RawLimit` / `Fail::CmdLimit` so `awk` reuses `support` limit formatting and `write_stderr_parts` instead of local copies. Affected callers: `support::limit` callers unchanged. Rollback: revert `support/mod.rs` hunk.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm `feat/l14a-s4` and scope boundaries.
- [ ] **Lot 1 — Oracle cases**: record groups `19`, `24–28`, `29a`, `30`, `31a`, `32`, `41a`, `51a`, `69a`, `73b`.
- [ ] **Lot 2 — Metered VFS, RawLimit & AWK CLI/runner**: unit, parity, direct (`68a`), and `M4_awk` tests pass.
- [ ] **Lot 3 — Final validation**: `node tools/build.mjs`, parity + unit tests, `make size`, `tmp/lane.bundle`, `tmp/REPORT.md`.
