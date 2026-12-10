# feat: L9b slice S6 follow-up — readlink, stat (split from cp, mv, ln, readlink, stat)

## Objective
Implement the follow-up slice moved out of PR #109 (`tmp/l9b-s6c-readlink-stat.patch`):
`readlink` and `stat` (spec L9b sections 5.29-5.30) with the shared `support/mode_fmt`
module, oracle cases under `test/cases/l9b-s6/`, a parity replay update and direct tests.
The branch stacks on `feat/l9b-s6-copy-meta` (PR #109, `cp` alone); `mv`/`ln` stay with
the sibling follow-up slice and are not implemented here.

## Scope / Guardrails
- Scope limited to the readlink/stat slice of spec L9b; branch
  `feat/l9b-s6c-readlink-stat`, stacked on `feat/l9b-s6-copy-meta`.
- Make-only workflow; branch work in worktree `tmp/l9b-s6c`.
- Commits via the lane clone and bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence comes only from the lot spec (errata E1-E26) and black-box oracle
  recordings (`tools/parity-record.mjs` against the just-bash adapter); no reference
  source read. The moved-out patch is adapted to the folded `SliceFrame` machine of
  this base (`BR109-EX1`), not applied literally.
- Cases 16, 17, 18 and 22 build symlink fixtures with `ln -s` (sibling slice S6b, not
  on this base): they are recorded against the reference and held under the local
  pending key `pending-ln-fixtures-s6b` in the parity file (the section 2.4 item 6
  pattern), with exact direct proof through the JS `fs.symlink` API in
  `test/l9b-s6-direct.test.mjs` until S6b lands.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/readlink.rs`
  - `kernel/src/cmd/stat.rs`
  - `kernel/src/cmd/cp.rs` (only the shared-machine dispatch: `F_CANON`, the
    `readlink`/`stat` arms of `build` and of the reply dispatch in `run_once`, and
    routing the `start_loop` suspend tail through `SliceFrame::finish`)
  - `kernel/src/cmd/support/mode_fmt.rs`
  - `kernel/src/cmd/support/mod.rs` (only the `mode_fmt` module line)
  - `kernel/src/cmd/mod.rs` (only section 2.4 item 1: the `COVERAGE_FEATURES.len()` literal)
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only section 2.4 item 4)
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
  - `kernel/build.rs`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/mem/**`,
    `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/base64.rs`,
    `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`,
    `kernel/src/fiber.rs`, every other file of `kernel/src/cmd/` and
    `kernel/src/cmd/support/`, `host/**`, `types/**`, `wit/**`, `tools/**`,
    `harness/**`, `DIVERGENCES.md`, `size-budget.json`, `test/parity/exclusions.json`,
    `spec/lots/L9b.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/support/slice.rs` under `BR-s6c-EX1` below
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR-s6c-EX1`: fold `readlink`/`stat` resumable state into the existing
  `support::slice::SliceFrame`, as `cp` does (`BR109-EX1`): the frame constructor is
  parameterized by command name and format, `resume` routes `readlink`/`stat` to the
  shared machine, and the reply slots are reused (`cur_dest` holds the canonical path,
  `dst_real` the visited set or the `stat` format, `count.value` the hop count).
  Reason: a separate frame type would add a `drop_in_place` instantiation and breach
  rule r10 (266) under the existing ceiling, which this slice must not raise, and a
  `ManuallyDrop`-style frame would leak buffers on a fiber cancel. The review
  fix on PR #123 adds `SliceFrame::finish` there (the shared
  resume-then-box-suspend tail, used by `cp`/`readlink`/`stat` and `run_slice`).
  Impact: `kernel/src/cmd/support/slice.rs` only; `cp` and `head`/`tail` behaviour is unchanged
  (the dispatch matches on the existing `cmd` strings). Rollback: revert the fold
  commit and give `readlink`/`stat` their own frame at the r10 cost.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s6c`, branch `feat/l9b-s6c-readlink-stat`, stacked on
    `feat/l9b-s6-copy-meta` at the cp flush fix.
  - [x] Baseline build green; gzip 403685 bytes, R4 panic sites 3164 (same grep method
    before and after).
  - [x] Confirm scope boundaries; `BR-s6c-EX1` declared above.
- [x] **Lot 1 — Commands and support module**
  - [x] `support/mode_fmt`, `readlink`, `stat` on the folded machine (buffered output,
    `fs_err` diagnostics, section 5.32 row 11 limit).
  - [x] Lot gate: build (`node tools/build.mjs`) and `cargo test` for the touched modules.
- [x] **Lot 2 — Oracle cases**
  - [x] Cases 16-24 and 29 recorded against the just-bash adapter (black box); cases 01,
    02 and 30 extended with the readlink/stat steps this base can replay.
  - [x] `test/parity/l9b-s6.test.mjs` replay plus direct proof of the pending
    `ln`-fixture cases (16, 17, 18, 22) and the `stat` Modify line.
  - [x] `test/l9b-s6-*.test.mjs` direct tests (row 11 limit, snapshot-pinned texts).
- [ ] **Lot N — Final validation**
  - [x] Narrow tests green; gzip delta against the 4500-byte cap and R4 delta reported.
  - [x] Merge `origin/main`, size gate green under the existing caps (no-growth rule
    reported as measured delta); bundle the branch and write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
