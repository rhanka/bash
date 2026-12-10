# feat: L9b S3 follow-up paste (s3d)

## Objective
Build the `paste` follow-up slice of lot L9b S3 (`spec/lots/L9b.md` section
5.17) from `tmp/followup-paste.patch` of the parent PR #111, adapted onto the
lean `tac`/`rev` base of `feat/l9b-s3-line-filters`, to just-bash parity
proven by recorded oracle cases. Stop lines of spec section 2.3 for slice S3
(1,200 hand-written lines, 3,800 gzip bytes) apply to this follow-up slice.

## Scope / Guardrails
- Scope limited to `paste`, its slice-frame fields, the `K_PASTE` kind, the
  registry counts, the paste cases and the parity test (see below).
- Make-only workflow; branch work in worktree `tmp/l9b-s3d`.
- Commits via the lane clone (worktree index is read-only): atomic, at most
  150 hand-written changed lines each (`*.snap.json` is generated evidence,
  not hand-written, spec 2.3), author/committer Fabien Antoine, no AI
  attribution.
- Zero Python. All new text in English.
- Clean room: behaviour from the lot spec 5.17, the follow-up patch, existing
  tests and black-box runs of the parity recorder only; no reference source
  is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal, spec 2.4 item 1)
  - `kernel/src/cmd/support/lines.rs` (only the `K_PASTE` kind and its docs, spec 2.4 item 3)
  - `kernel/src/cmd/paste.rs`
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
  - every other file of `kernel/src/cmd/` (including `support/` files of L9b-1)
  - `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, `DIVERGENCES.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/L9b.md` (only if a recorded snapshot pins an `unverified` row of 5.17)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- **BR01-EX1**: reason — `paste` acquires operands itself (spec 5.17.2, no
  `support::Inputs` poll), so its resumable state must fold into the shared
  `SliceFrame` in `kernel/src/cmd/support/slice.rs` (the parent PR #101/#111
  pattern), which the S3 row of spec section 3 does not list; impact —
  `slice.rs` gains only kind dispatch for `K_PASTE` and one new field,
  `delims`; the remaining paste state reuses phase-disjoint fields of the
  lean frame (`idx`, `li`, `rev`/`lines_for`, `text`, `range_starts`,
  `range_ends`, `lines`), `head`/`tail`/
  `tac`/`rev` behaviour is unchanged, and no frame leaks when dropped while
  suspended; rollback — revert the slice commits, `paste` returns to the
  follow-up patch state.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s3d` (branch `feat/l9b-s3d-paste`, stacked on `feat/l9b-s3-line-filters`).
  - [x] Baseline build; gzip size and R4 count recorded before changes.
- [x] **Lot 1 — `paste` command**
  - [x] `kernel/src/cmd/paste.rs` (spec 5.17) + `K_PASTE` + `SliceFrame` group.
  - [x] Registry count 225 -> 227; `test/l1b-exec.test.mjs`, `test/l2.test.mjs` lists.
  - [x] Lot gate: build + `cargo test` for the touched modules.
- [x] **Lot 2 — Oracle cases**
  - [x] Cases 17-21 under `test/cases/l9b-s3/`, paste steps in 01/22/26, snapshots recorded black-box.
  - [x] `test/parity/l9b-s3.test.mjs`; Group D rows asserted directly with negative controls.
- [ ] **Lot N — Final validation**
  - [x] `node tools/build.mjs`; narrow tests green; size and R4 deltas measured.
  - [x] Merge `origin/main`; size gate (all rules except no-growth over base).
  - [ ] Bundle for the conductor; `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
