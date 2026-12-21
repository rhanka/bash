# Feat: jq builtins PR 5 (dates, streams, introspection)

## Objective
Implement the 13 remaining jq builtins from `spec/lots/JQB.md` PR 5 (`now`, `todate`, `fromdate`, `gmtime`, `mktime`, `strftime`, `strptime`, `tostream`, `fromstream`, `truncate_stream`, `builtins`, `debug`, `input_line_number`) with byte-for-byte parity against `just-bash` 3.6.0, reusing existing kernel date helpers and keeping R4 panic delta at 0.

## Scope / Guardrails
- Scope limited to `jq_core` builtins, `cli.rs` clock wiring for `now`, `jqb5` parity cases, `spec/lots/JQB.md`, and `DIVERGENCES.md` (if needed).
- Worktree `tmp/jq-b5`, commits made inside `tmp/jq-b5/tmp/lane-clone` and exported via `tmp/lane.bundle`.
- Atomic commits <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target`; serialize cargo/rustc machine-wide.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/jq_core/eval.rs`
  - `kernel/src/cmd/jq_core/cli.rs`
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dispatch.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dates.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/streams.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/tests.rs`
  - `test/cases/jqb5/**`
  - `test/parity/jqb5.test.mjs`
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
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/jq-b5` and clone `tmp/lane-clone`.
  - [x] Probe `just-bash` 3.6.0 oracle black-box for all 13 PR 5 builtins.
- [ ] **Lot 1 — Implementation**
  - [ ] Wire `Eval::now_ms` and `HostReq::Clock` / `virt_ms()` in `cli.rs` when filter calls `now`.
  - [ ] Add `dates.rs` (`now`, `todate`, `fromdate`, `gmtime`, `mktime`, `strftime`, `strptime`, `builtins`, `debug`, `input_line_number`).
  - [ ] Add `streams.rs` (`tostream`, `fromstream`, `truncate_stream`).
  - [ ] Register builtins and route in `builtins.rs` and `dispatch.rs`.
- [ ] **Lot 2 — Tests & Parity**
  - [ ] Add unit fuel-invariance tests in `builtins/tests.rs`.
  - [ ] Add `test/cases/jqb5/*.case.json`, record oracle snapshots, add `test/parity/jqb5.test.mjs`.
- [ ] **Lot 3 — Docs & Final Verification**
  - [ ] Build WASM, run `cargo test`, `node --test`, and `tools/size-gate.mjs`.
  - [ ] Update `spec/lots/JQB.md` (and `DIVERGENCES.md` if needed).
  - [ ] Remove `BRANCH.md` before final merge bundle and write `tmp/REPORT.md`.
