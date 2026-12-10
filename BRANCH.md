# feat: L9b slice S5 — mkdir rm (rmdir, touch, chmod, mktemp split out)

## Objective
Implement the first group of slice S5 of lot L9b (spec/lots/L9b.md sections
5.20-5.22): the create/remove commands `mkdir` and `rm`, with the shared
support module `fs_err`, oracle cases in `test/cases/l9b-s5/`, a parity replay
test and direct tests. The review of 09/12 split the original six-command
slice three ways for size: `touch`, `chmod` and `mktemp` moved to follow-up
branches as patches under `tmp/` (`l9b-s5-touch.patch`, `l9b-s5-chmod.patch`,
`l9b-s5-mktemp.patch`). The round-2 review (10/12) split `rmdir` out the same
way (`l9b-s5-rmdir.patch`) to meet both slice stop lines (1200 hand-written
lines and 5300 gzip bytes). Size cap for the slice: 5300 gzip bytes on
`dist/js/kernel/kernel.core.wasm`; at most 1200 hand-written changed lines
(recorded snapshots are generated output).

## Scope / Guardrails
- Scope limited to the Allowed Paths below; spec/lots/L9b.md is the contract.
- Make-only workflow; branch work in worktree `tmp/l9b-s5` (branch
  `feat/l9b-s5-create-remove`, based on `spec/l9b`).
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
    `COVERAGE_FEATURES.len()` literal and its lookup table)
  - `kernel/src/cmd/support/mod.rs` (only the module line of `fs_err`;
    the `date_parse` line left with `touch` to its follow-up patch)
  - `kernel/src/cmd/{mkdir,rm}.rs`
  - `kernel/src/cmd/support/fs_err.rs`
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
  - [x] Confirm worktree `tmp/l9b-s5`, branch `feat/l9b-s5-create-remove` on `spec/l9b`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
  - [x] Baseline build: `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c` = 406139; R4 panic sites = 3596.
- [x] **Lot 1 — Support**
  - [x] Coverage count recomputed per kept command set (the `CmdCtx::next_random` accessor of section 4.4 was dropped in the round-2 fix and returns with `mktemp`).
  - [x] `kernel/src/cmd/support/fs_err.rs` (spec section 4.2).
  - [x] `kernel/src/cmd/support/date_parse.rs` (sections 5.8.1 and 5.23).
  - [x] Lot gate: `cargo test` for the kernel compiles; narrow `cargo test cmd` green.
- [x] **Lot 2 — mkdir, rm (rmdir split out in the round-2 fix)**
  - [x] The command files (sections 5.20-5.22) on the section 4.3 pattern.
  - [x] Lot gate: release build (`node tools/build.mjs`) green; manual smoke in node.
- [x] **Lot 3 — touch, chmod, mktemp (split out by the 09/12 review)**
  - [x] The three command files (sections 5.23-5.25), with the review cuts;
    reverted here by fix-forward commits and kept as patches under `tmp/`.
  - [x] Lot gate: release build green; manual smoke in node.
- [x] **Lot 4 — Cases and tests**
  - [x] Case files `test/cases/l9b-s5/` (section 6.5), snapshots recorded with the oracle.
  - [x] `test/parity/l9b-s5.test.mjs` modelled on `test/parity/l9b1.test.mjs`, Group D direct assertions.
  - [x] `test/l9b-s5-direct.test.mjs`: restricted registry for the kept commands.
  - [x] Registry assertions in `test/l2.test.mjs` / `test/l1b-exec.test.mjs` recomputed from the built registry.
  - [x] Lot gate: `node --test test/parity/l9b-s5.test.mjs test/l9b-s5-direct.test.mjs` green; negative controls quoted in the report.
- [ ] **Lot N — Final validation**
  - [ ] Size delta at or under the 5300-byte cap; R4 delta reported (production/test split). (Over cap: see `tmp/REPORT.md`.)
  - [x] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
