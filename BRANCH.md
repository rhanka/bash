# feat: L9b slice S6 — cp (split from cp, mv, ln, readlink, stat)

## Objective
Implement slice S6 of lot L9b (`spec/lots/L9b.md` section 5.26): `cp` alone, with
the shared `support/fs_err` module, 9 oracle cases under `test/cases/l9b-s6/`, a
parity replay file and direct tests. The review split (PR #109) moves `mv`+`ln` to
`tmp/l9b-s6b-mv-ln.patch` and `readlink`+`stat` (with `support/mode_fmt`) to
`tmp/l9b-s6c-readlink-stat.patch` for follow-up branches, applied in that order.

## Scope / Guardrails
- Scope limited to slice S6 of spec L9b; branch `feat/l9b-s6-copy-meta`.
- Make-only workflow; branch work in worktree `tmp/l9b-s6`.
- Commits via the lane clone and bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence comes only from the lot spec and black-box oracle recordings
  (`tools/parity-record.mjs` against the just-bash adapter); no reference source read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only section 2.4 item 1: the `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/support/mod.rs` (only the module line of `fs_err`)
  - `kernel/src/cmd/support/fs_err.rs`
  - `kernel/src/cmd/cp.rs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only section 2.4 item 4)
  - `test/parity/exclusions.json` (only removal of this slice's own pending entries; none present on this base)
  - `test/cases/l9b-s6/**`
  - `test/parity/l9b-s6.test.mjs`
  - `test/l9b-s6-*.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/build.rs`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/num/**`,
    `kernel/src/format/**`, `kernel/src/base64.rs`, every other file of `kernel/src/cmd/`
    and `kernel/src/cmd/support/`, `host/**`, `types/**`, `wit/**`, `tools/**`,
    `harness/**`, `DIVERGENCES.md`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none beyond the allowed list above
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR109-EX1` (round-2 review on PR #109): fold the `cp` resumable state into
  the existing `support::slice::SliceFrame` and add the traversal limit indices
  beside the existing `I_` set. Reason: a `ManuallyDrop` frame leaks its buffers
  when the fiber cancels a suspended `cp`; a plain new frame type would add a
  `drop_in_place` instantiation and breach rule r10 (266) under the existing
  ceiling, which this fix must not raise. Impact: `kernel/src/cmd/support/slice.rs`
  gains the `cp` fields, a `cp_frame` constructor and a `cmd == "cp"` dispatch in
  `SliceFrame::resume`; `kernel/src/cmd/support/mod.rs` re-exports the frame type
  and constructor; `kernel/src/limits.rs` gains `I_TRAVERSAL_ENTRIES` and
  `I_TRAVERSAL_DEPTH`. Head/tail behaviour is unchanged (the new fields stay
  empty under `head`/`tail`). Rollback: revert the fold commits; the plain-field
  `Loop` commit before them keeps the leak fix at r10 267 for a conductor raise.
  Round-3 addendum: `cp` also rides the existing `Inputs` cursor and in-flight
  slot (`kernel/src/cmd/support/inputs.rs` gains `index`/`advance`/`access`
  accessors), so the frame carries no duplicate index or access field; `poll`
  never runs under `cp`, so the slot stays free. The slice `count` slot likewise
  holds the walk entry count and then the failed traversal limit index under
  `cp` only. Rollback: revert the addendum commits and restore the frame fields.
  Round-4 addendum (fix4): the `cp` flush rides two plain cursor fields (`fpos`,
  `fchecked`) on the same folded frame, so the chunked flush suspends on
  `CmdPoll::Yield` and resumes at the chunk boundary instead of spinning inside the
  call while the yield condition (fuel, or full observability buffers) can only
  clear after returning to the host; head/tail never touch them. Rollback: revert
  the addendum commits and restore the whole-buffer flush.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s6`, branch `feat/l9b-s6-copy-meta`, at `spec/l9b`.
  - [x] Baseline build green; gzip 406139 bytes, R4 panic sites 3596.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [x] **Lot 1 — Commands and support modules**
  - [x] `support/fs_err`, `cp` (buffered output, traversal pre-flight, `fs_err` diagnostics).
  - [x] Lot gate: build (`node tools/build.mjs`) and `cargo test` for the touched modules.
- [x] **Lot 2 — Oracle cases**
  - [x] 9 cases `test/cases/l9b-s6/` recorded against the just-bash adapter (black box);
    the `P-L9b-17` merge steps ride in case 05 and replay strict (see `tmp/REPORT-fix.md`).
  - [x] `test/parity/l9b-s6.test.mjs` replay plus Group D (`P-L9b-13`) direct assertions.
  - [x] `test/l9b-s6-*.test.mjs` direct tests (traversal limits, directory metadata).
- [ ] **Lot N — Final validation**
  - [ ] Narrow tests green; gzip delta against the 4500-byte cap and R4 delta reported.
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT-fix.md` and the split patches.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
