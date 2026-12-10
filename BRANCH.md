# feat: L9b slice S5 follow-up — mktemp (l9b-s5e)

## Objective
Build the `mktemp` follow-up slice of lot L9b S5 from the patch
`tmp/l9b-s5-mktemp.patch` left by PR #107, stacked on
`feat/l9b-s5-create-remove`: `kernel/src/cmd/mktemp.rs` (spec section 5.25,
errata E18 on `main`), the `CmdCtx::next_random` accessor (section 4.4),
oracle cases 24-28 in `test/cases/l9b-s5/` plus the mktemp rows of cases
01/02, a parity replay update and direct tests. Stop lines of section 2.3
for this follow-up: at most 1200 hand-written changed lines (recorded
snapshots are generated output) and 5300 gzip bytes of growth on
`dist/js/kernel/kernel.core.wasm`.

## Scope / Guardrails
- Scope limited to the Allowed Paths below; spec/lots/L9b.md is the contract.
- Make-only workflow; branch work in worktree `tmp/l9b-s5e` (branch
  `feat/l9b-s5e-mktemp`, stacked on `feat/l9b-s5-create-remove`, PR #107).
- Commits via the lane clone (`tmp/lane-clone`), at most 150 changed lines
  each, author/committer `Fabien Antoine <fabien.antoine@m4x.org>`, no
  AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence: the lot spec rows, our case files, and black-box runs
  of `tools/parity-record.mjs` against the just-bash adapter. No reference
  source is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec section 2.4 items 1-2: the
    `COVERAGE_FEATURES.len()` literal and the `CmdCtx::next_random` accessor)
  - `kernel/src/cmd/mktemp.rs`
  - `test/cases/l9b-s5/**`
  - `test/parity/l9b-s5.test.mjs`
  - `test/l9b-s5-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec section 2.4 item 4)
  - `test/parity/exclusions.json` (only removal of this slice's own
    `pending-l9b-s5` entries, if any are present)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `DIVERGENCES.md` (rows are registered by the conductor, never here)
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including other slices' files and the L9b-1 support
    files), `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`, and
    every other entry of `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none beyond the Forbidden list above
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s5e`, branch `feat/l9b-s5e-mktemp` stacked on PR #107.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
  - [x] Baseline build: `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` = 403859.
- [x] **Lot 1 — mktemp command**
  - [x] Apply `tmp/l9b-s5-mktemp.patch` adapted to the current frame
    (`cmd_mkdir::{Phase, Task}`, `fs_err::reason`/`fail_of`): restore
    `CmdCtx::next_random` (section 4.4) and recompute the coverage count.
  - [x] Registry assertions in `test/l2.test.mjs` / `test/l1b-exec.test.mjs`
    recomputed from the built registry (17 names, 235 features).
  - [x] Lot gate: release build green; narrow `cargo test cmd` green.
- [x] **Lot 2 — Cases and tests**
  - [x] Case files 24-28 plus the mktemp rows of 01/02 (section 6.5),
    snapshots recorded with the oracle by running `tools/parity-record.mjs`.
  - [x] `test/parity/l9b-s5.test.mjs`: strict replay of 20 cases plus the
    S-L9b-3 runCaseDirect-style proof (a full-name case is `unstable` for
    the recorder, so it has no snapshot).
  - [x] `test/l9b-s5-direct.test.mjs`: draw order, charset, modes 0600/0700,
    collision retry, status-1 exhaustion, missing `/tmp`, restricted shell.
  - [x] Lot gate: `node --test test/parity/l9b-s5.test.mjs
    test/l9b-s5-direct.test.mjs` green; negative controls quoted in the report.
- [ ] **Lot N — Final validation**
  - [ ] Size delta at or under the 5300-byte cap; R4 delta reported.
  - [ ] Merge `origin/main`, run `make size`, bundle; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
