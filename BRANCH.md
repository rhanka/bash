# feat: L9b slice S5b — rmdir (follow-up slice split out of S5)

## Objective
Build the follow-up slice from `tmp/l9b-s5-rmdir.patch` (moved out of the
parent slice `feat/l9b-s5-create-remove`, PR #107, to meet its stop lines):
apply the `rmdir` command (spec/lots/L9b.md section 5.21) onto the stacked
base, record and pass its oracle cases (sections 06, 07, 08, 32, 36 of slice
S5, plus the `rmdir` steps restored in cases 01-help and 02-coverage), and
keep the section 2.3 slice stop lines for this command (at most 1200
hand-written changed lines and 5300 gzip bytes on
`gzip -9c dist/js/kernel/kernel.core.wasm | wc -c`; recorded `*.snap.json`
are generated output, not counted).

## Scope / Guardrails
- Scope limited to the Allowed Paths below; spec/lots/L9b.md section 5.21
  (on `main`, with its errata) is the contract.
- Make-only workflow; branch work in worktree `tmp/l9b-s5b` (branch
  `feat/l9b-s5b-rmdir`, stacked on `feat/l9b-s5-create-remove`).
- Commits via the lane clone (`tmp/lane-clone`), at most 150 changed lines
  each, author/committer `Fabien Antoine <fabien.antoine@m4x.org>`, no
  AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence: the lot spec rows, our case files, and black-box runs
  of `tools/parity-record.mjs` against the just-bash adapter. No reference
  source is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec section 2.4 item 1: the
    `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/rmdir.rs`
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
  - `size-budget.json`, `tools/**`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including `mkdir.rs`, `rm.rs` and the `support/`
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
  - [x] Confirm worktree `tmp/l9b-s5b`, branch `feat/l9b-s5b-rmdir` stacked on `feat/l9b-s5-create-remove`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
  - [x] Baseline build: `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` = 403859; R4 panic sites = 3466.
- [ ] **Lot 1 — rmdir command**
  - [ ] `kernel/src/cmd/rmdir.rs` (section 5.21) on the shared `cmd_mkdir` helpers of `mkdir.rs`.
  - [ ] Coverage count recomputed (230 -> 232) and command lists updated (section 2.4 items 1 and 4).
  - [ ] Lot gate: release build (`node tools/build.mjs`) green; narrow `cargo test` for touched modules.
- [ ] **Lot 2 — Cases and tests**
  - [ ] Case files 01-help and 02-coverage regain their `rmdir` steps; cases 06, 07, 08, 32, 36 added; snapshots recorded with the oracle.
  - [ ] `test/parity/l9b-s5.test.mjs`: Group D direct assertion for case 08 (P-L9b-10) restored; report count 15 -> 20.
  - [ ] `test/l9b-s5-direct.test.mjs`: restricted registry gains `rmdir`.
  - [ ] Lot gate: `node --test test/parity/l9b-s5.test.mjs test/l9b-s5-direct.test.mjs` green.
- [ ] **Lot N — Final validation**
  - [ ] Size delta at or under the 5300-byte cap for this command; R4 delta reported.
  - [ ] Merge `origin/main` in the lane clone; `make size` green except the no-growth-over-base rule (report the measured delta).
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
