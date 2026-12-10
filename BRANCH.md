# feat: L9b slice S3 follow-up — nl

## Objective
Land the `nl` follow-up slice of lot L9b (`spec/lots/L9b.md` section 5.16):
apply `tmp/followup-nl.patch` from the parent PR #111 onto
`feat/l9b-s3-line-filters`, adapted to the current code and to the spec
errata on `main`, proven by the recorded oracle cases and direct
Group D assertions.

## Scope / Guardrails
- Scope limited to `nl`, its `K_NL` kind in `support/lines`, the shared
  frame fields in `support/slice` (BR01-EX1), registry counts, the slice
  cases and the parity test (see below).
- Make-only workflow; branch work in worktree `tmp/l9b-s3c`.
- Commits via the lane clone (worktree index is read-only): atomic, at
  most 150 hand-written changed lines each, author/committer
  Fabien Antoine, no AI attribution.
- Zero Python. All new text in English.
- Clean room: behaviour from the lot spec, existing tests and
  black-box runs of the parity recorder only; no reference source is
  read or copied.
- Stop lines of spec section 2.3 apply to this slice against its base
  `feat/l9b-s3-line-filters`: at most 1,200 hand-written changed lines
  (recorded `*.snap.json` excluded) and at most 3,800 gzip bytes of
  `dist/js/kernel/kernel.core.wasm` growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal, spec 2.4 item 1)
  - `kernel/src/cmd/nl.rs`
  - `kernel/src/cmd/support/lines.rs` (only the `K_NL` kind and its comments)
  - `kernel/src/cmd/support/slice.rs` (only under BR01-EX1 below)
  - `test/cases/l9b-s3/**`, `test/parity/l9b-s3.test.mjs`, `test/l9b-s3-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec 2.4 item 4 registry lists)
  - `test/parity/exclusions.json` (only removal of this slice's own pending entries)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`,
    `kernel/src/num/**`, `kernel/src/format/**`, `kernel/src/base64.rs`,
    `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`, `kernel/src/fiber.rs`
  - every other file of `kernel/src/cmd/` (including `support/` files other
    than `lines.rs`/`slice.rs` above)
  - `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `DIVERGENCES.md`
  - `size-budget.json`, `tools/size-gate.mjs` (never edit, never raise a cap)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/L9b.md` (only if a recorded snapshot differs from its rows)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR01-EX1` (shared frame): reason — `nl` state (style, format, width,
  separator, counter, increment) folds into the existing `SliceFrame`
  (`kernel/src/cmd/support/slice.rs`, the parent PR #101/#111 pattern),
  outside the spec section 3 list; impact — `slice.rs` gains plain
  fields and one kind dispatch only, `head`/`tail`/`tac`/`rev`
  behaviour is unchanged, and a frame dropped while suspended drops
  every buffer through the one existing drop glue; rollback — revert
  the `nl` commits.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s3c` (branch `feat/l9b-s3c-nl`, stacked
    on `feat/l9b-s3-line-filters` = PR #111).
  - [x] Baseline build; gzip size and R4 count recorded before changes.
- [x] **Lot 1 — Merge `origin/main`** (size-gate base; spec errata E1-E26)
- [x] **Lot 2 — `nl` command** on the shared `SliceFrame` (`K_NL` kind).
  - [x] Lot gate: build + `cargo test` for the touched modules.
- [x] **Lot 3 — Oracle cases**: `01`/`02`/`12`-`16`/`22`/`25`/`26` under
  `test/cases/l9b-s3/`, snapshots recorded black-box; Group D
  `P-L9b-6` (case `16`) and the limits row (case `22`) asserted
  directly, with negative controls.
- [x] **Lot N — Final validation**
  - [x] `node tools/build.mjs`; narrow tests green; size gate vs
    `origin/main` (every rule but no-growth-over-base, which has no
    signed raise yet; the measured delta is reported).
  - [x] Bundle for the conductor; `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
