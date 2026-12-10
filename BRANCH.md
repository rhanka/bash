# feat: L9b S3 follow-up — uniq (stacked on PR #111)

## Objective
Build the `uniq` follow-up slice of lot L9b S3 (`spec/lots/L9b.md` section
5.13) from `tmp/followup-uniq.patch` (moved out of PR #111 by BR04-EX1),
adapted onto `feat/l9b-s3-line-filters`: the `uniq` command with its INPUT
OUTPUT form, the shared `support/fs_err` words, and the S3 oracle cases
01-06, 22, 23, 26, 27, to just-bash parity proven by recorded snapshots and
direct Group D assertions. Stop lines, judged against the stacked base:
at most 1,200 hand-written changed lines and at most 3,800 gzip bytes of
`dist/js/kernel/kernel.core.wasm` (spec section 2.3, S3 row).

## Scope / Guardrails
- Scope limited to `uniq.rs`, `support/fs_err.rs`, the `support/lines.rs`
  kind constant, the `SliceFrame` fields/dispatch (BR05-EX1 below), registry
  counts, the slice cases and parity test (see below).
- Make-only workflow; branch work in worktree `tmp/l9b-s3b`.
- Commits via the lane clone (worktree index is read-only): atomic, at most
  150 changed lines each, author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English.
- Clean room: behaviour from the lot spec, existing tests and black-box runs
  of the parity recorder only; no reference source is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal, spec 2.4 item 1)
  - `kernel/src/cmd/support/mod.rs` (only the `lines` and `fs_err` module declarations, spec 2.4 item 3)
  - `kernel/src/cmd/uniq.rs`
  - `kernel/src/cmd/support/fs_err.rs` (consumer-created under spec 2.4 item 3; owner S5 drops its copy at rebase)
  - `kernel/src/cmd/support/lines.rs`
  - `kernel/src/cmd/support/slice.rs` (BR05-EX1 only: uniq fields and kind dispatch)
  - `test/cases/l9b-s3/**`, `test/parity/l9b-s3.test.mjs`, `test/l9b-s3-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec 2.4 item 4 registry lists)
  - `test/parity/exclusions.json` (only removal of this slice's own pending entries)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`,
    `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/base64.rs`,
    `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`, `kernel/src/fiber.rs`
  - every other file of `kernel/src/cmd/` (including `support/` files of L9b-1)
  - `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `DIVERGENCES.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/L9b.md` (unverified rows of 5.16 are amended only if a snapshot differs; see Feedback Loop)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR01-EX1` (review-111-r1 fix round): reason — Blocking 2 needs the S3 state
  folded into the existing `SliceFrame` (`kernel/src/cmd/support/slice.rs`, the
  PR #101 pattern) and the review's non-blocking output-cap helper in
  `kernel/src/cmd/support/mod.rs`, both outside the allowed list above; impact —
  `slice.rs` gains fields and kind dispatch only, `head`/`tail` behaviour is
  unchanged, and no frame leaks when dropped while suspended; rollback — revert
  the fix-round commits.
- `BR03-EX1` (review-111-r2 fix round): reason — the slice breaches the
  spec 2.3 stop lines (3,800 gz, 1,200 hand lines); impact — `paste` is
  removed from this branch and kept as a follow-up patch at
  `tmp/followup-paste.patch` for a follow-up PR judged vs its successive
  base; rollback — apply that patch.
- `BR04-EX1` (review-111-r2 fix round, continued): reason — the remaining
  four commands still breach both stop lines, and after `nl` removal the
  three remaining still breach the 3,800 gz cap; impact — `nl` is removed
  to `tmp/followup-nl.patch` and `uniq` (with its `fs_err` consumer copy)
  to `tmp/followup-uniq.patch`, leaving `tac` and `rev` on this branch;
  rollback — apply the uniq, nl and paste patches in that order.
- `BR05-EX1` (this follow-up slice): reason — `uniq` folds its run state
  into the existing `SliceFrame` (`kernel/src/cmd/support/slice.rs`, the
  BR01-EX1 pattern inherited from the stacked base) instead of a second
  frame type; impact — `slice.rs` gains uniq fields and kind dispatch only,
  `head`/`tail`/`tac`/`rev` behaviour is unchanged, and no frame leaks when
  dropped while suspended; rollback — revert the follow-up commits.
- `BR02-EX1` (review-111-r2 fix round): reason — NB1 needs uniq's private
  errno words replaced by the shared `support/fs_err` (spec 2.4 item 3
  consumer-creates rule); impact — `fs_err.rs` is created byte-identical to
  the S5 owner copy (`reason`/`fail_of`), `uniq` calls it, and S5 drops its
  copy at rebase; rollback — revert the fix-round commits. This replaces the
  earlier local rendering of the same words in `uniq.rs`.
- `BR06-EX1` (review-117-r1 fix round): reason — Blocking 1 (the OUTPUT
  clone must not swallow allocation failure) and the review's three size
  savings need `uniq` to split its operand vector by move, flatten output
  through `KChunks::chunks()`, and reuse `SliceFrame.line` instead of the
  second `cur` field; impact — `slice.rs` loses the `cur` field only
  (`tac`/`rev` already use `line`), no behaviour change beyond `Fail::Mem`
  no longer becoming stdout, plus the S3 case 28 oracle rows for the
  Final_Sigma ignorable gap (non-blocking residual); rollback — revert the
  fix-round commits.
- Conditional path used as pre-declared above: `spec/lots/L9b.md` amended for
  the rows the snapshots pinned (5.13 non-ASCII fold, 5.15 `rev` scan, 5.16
  `nl` START text and `2.5` width). No other conditional path touched.
- Size gate (review fix round): the five commands now fold into the shared
  `SliceFrame` (`support/slice.rs`, `BR01-EX1` above) with plain owned fields —
  no `ManuallyDrop`, no `unsafe`, and a frame dropped while suspended drops
  every buffer. r10 stays 266/266 (ranges became parallel `KVec<u64>` vectors).
  Caps and rule ceilings all pass under the existing budget; node no-growth vs
  the main base build still needs an owner `sizeRaise` decision (core
  +13,550 gz, eager +15 gz at `d2b4c49d`); none exists in the base Track
  store, so `size-budget.json` is untouched and the exact request is in
  `tmp/REPORT-fix.md` for the conductor.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s3b` (branch `feat/l9b-s3b-uniq`, stacked on PR #111).
  - [x] Baseline build; gzip size recorded before changes (402,473 bytes).
- [x] **Lot 1 — Shared support**
  - [x] `support/fs_err.rs` (spec 4.2) + `mod.rs` declaration; `K_UNIQ` in `support/lines.rs`.
- [x] **Lot 2 — Command**
  - [x] `uniq` (incl. OUTPUT write) folded into `SliceFrame` (BR05-EX1); registry count 225 -> 229.
- [x] **Lot 3 — Oracle cases**
  - [x] Cases 01-06, 22, 23, 26, 27 under `test/cases/l9b-s3/`, snapshots re-recorded black-box.
  - [x] `test/parity/l9b-s3.test.mjs`; Group D `P-L9b-4` asserted directly with final fs and negative controls.
- [x] **Lot N — Final validation**
  - [x] `node tools/build.mjs`; narrow tests green; size and R4 deltas measured.
  - [x] Bundle for the conductor; `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
