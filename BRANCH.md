# feat: L9b slice S6b — mv and ln (follow-up of S6 cp, PR #109)

## Objective
Apply the follow-up slice cut from PR #109 (`tmp/l9b-s6b-mv-ln.patch`): `mv` and
`ln` (spec L9b sections 5.27-5.28) on the shared resumable machine in `cp.rs`,
with oracle cases under `test/cases/l9b-s6/`, parity replay and direct tests.
`readlink`+`stat` stay with the S6c follow-up branch. The four cases that probed
links with `readlink` (08, 13, 14, 28) drop that probe in this slice: the
snapshot filesystem diff already carries the exact link targets. S6c lands the
section 6.6 cases for `readlink` and `stat` (ids 16-24 and 29) and restores the
dropped `readlink` probes in cases 08, 13, 14 and 28, not only ids 16-19.

## Scope / Guardrails
- Scope limited to slice S6b of spec L9b; branch `feat/l9b-s6b-mv-ln`, stacked
  on `feat/l9b-s6-copy-meta` (PR #109).
- Make-only workflow; branch work in worktree `tmp/l9b-s6b`.
- Commits via the lane clone and bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence comes only from the lot spec and black-box oracle recordings
  (`tools/parity-record.mjs` against the just-bash adapter); no reference source read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only section 2.4 item 1: the `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/support/mod.rs` (only the module line of `fs_err`)
  - `kernel/src/cmd/support/fs_err.rs` (read-only on this base; already merged by S6)
  - `kernel/src/cmd/cp.rs`
  - `kernel/src/cmd/mv.rs`
  - `kernel/src/cmd/ln.rs`
  - `kernel/src/cmd/support/slice.rs` (only under BR109-EX1 below: `pos`/`checked`
    flush fields, the `cp`/`mv`/`ln` resume dispatch, the `cmd` parameter of
    `cp_frame`, and the `cmd` field visibility)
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
  S6b addendum (this branch): `mv` and `ln` ride the same folded frame instead of
  the patch's separate `Loop` struct, so no new `drop_in_place` instantiation is
  added (rule r10). `slice.rs` gains only the chunked-flush `pos`/`checked`
  fields, the three-command resume dispatch, and the `cmd` parameter of
  `cp_frame`; the mode derives from the frame `cmd` name, the operand index and
  access ride `Inputs`, and the walk count rides the `count` slot. The patch's
  standalone `Loop` is not taken. Rollback: revert the S6b machine commits; `cp`
  keeps the PR #109 form.
  Round-4 addendum (fix4, merged from the parent): the shared `cp`/`mv`/`ln`
  flush rides the single `pos`/`checked` cursor pair above, so the chunked flush
  suspends on `CmdPoll::Yield` and resumes at the chunk boundary instead of
  spinning inside the call while the yield condition (fuel, or full observability
  buffers) can only clear after returning to the host; `reply_walk` defers a
  traversal failure behind the flush (limit index in the `count` slot,
  `P_FLUSH_OUT`) instead of writing both buffers inline. Head/tail never touch
  the cursor. Rollback: revert the parent merge and restore the inline flush.
- `BR119-EX1` (round-1 review on PR #119): widen the `P-L9b-13` row of section 9.1
  in `spec/lots/L9b.md` (not in the allowed list above) to name the into-itself
  wording difference of cases 06/10. Reason: section 9.1 is the registration source
  the conductor copies into `DIVERGENCES.md` at registration; as written it
  understates the divergence. Impact: documentation only, one row; `DIVERGENCES.md`
  itself stays untouched here. Rollback: revert the row hunk.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s6b`, branch `feat/l9b-s6b-mv-ln`, stacked on `feat/l9b-s6-copy-meta`.
  - [x] Baseline build green; gzip 406139 bytes, R4 panic sites 3596.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [x] **Lot 1 — Commands and support modules**
  - [x] `support/fs_err`, `cp` (buffered output, traversal pre-flight, `fs_err` diagnostics).
  - [x] Lot gate: build (`node tools/build.mjs`) and `cargo test` for the touched modules.
- [x] **Lot 2 — Oracle cases**
  - [x] Oracle cases `test/cases/l9b-s6/` recorded against the just-bash adapter (black box);
    the `P-L9b-17` merge steps ride in case 05 and replay strict (see `tmp/REPORT-fix.md`).
  - [x] `test/parity/l9b-s6.test.mjs` replay plus Group D (`P-L9b-13`) direct assertions.
  - [x] `test/l9b-s6-*.test.mjs` direct tests (traversal limits, directory metadata).
- [ ] **Lot N — Final validation**
  - [ ] Narrow tests green; gzip delta against the 4500-byte cap and R4 delta reported.
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT-fix.md` and the split patches.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
