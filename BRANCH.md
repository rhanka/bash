# feat: L9b slice S1 — dirname printenv whoami hostname clear

## Objective
Implement L9b slice S1 exactly as specified in `spec/lots/L9b.md` sections
5.1-5.6, 5.33, 5.34 and 6.1: five new leaf commands (28-name lot, slice S1),
oracle cases in `test/cases/l9b-s1/`, parity and direct tests.
Fix-forward on PR #105 (review of 10/12): `which` moves to the follow-up
branch `feat/l9b-s1b-which` (its code is kept in `tmp/which.patch`) so this
slice stays inside the 2600-byte gzip stop line; the coverage count stays
225 here and `which` raises it to 227 on the follow-up.

## Scope / Guardrails
- Scope limited to slice S1 allowed paths below; behaviour authority is
  `spec/lots/L9b.md` for S1 plus the recorded just-bash snapshots.
- Make-only workflow; branch work in worktree `tmp/l9b-s1`
  (branch `feat/l9b-s1-arg-env`).
- Commits via the lane clone (worktree index is read-only): each commit at
  most 150 changed lines, author/committer
  `Fabien Antoine <fabien.antoine@m4x.org>`, English messages, no AI
  attribution. Bundle handed to the conductor; no push, no PR.
- Zero Python. All new text in English.
- Clean room: no reference source read; snapshots are recorded by running
  `tools/parity-record.mjs` against the just-bash adapter (black box) and
  never edited afterwards.
- Rust release builds only, `nice -n 19`, `CARGO_BUILD_JOBS=4`, one cargo
  compilation machine-wide. No full `make check`; narrow tests only.
- Size budget for S1: at most 2600 gzip bytes over the base
  `dist/js/kernel/kernel.core.wasm`; at most 1200 hand-written changed
  lines including tests and cases (recorded snapshots excluded).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal of
    spec section 2.4 item 1: stays 225 here; 227 belongs to the `which`
    follow-up)
  - `kernel/src/cmd/dirname.rs`
  - `kernel/src/cmd/printenv.rs`
  - `kernel/src/cmd/whoami.rs`
  - `kernel/src/cmd/hostname.rs`
  - `kernel/src/cmd/clear.rs`
  - `test/cases/l9b-s1/**`
  - `test/parity/l9b-s1.test.mjs`
  - `test/l9b-s1-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only the
    `getCommandNames()` / `coverageFeatures()` registry assertions of
    spec section 2.4 item 4)
  - `test/parity/exclusions.json` (only removal of this slice's own
    `pending-l9b-s1` entries, if present)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`
  - every other file of `kernel/src/cmd/` (in particular the `support/`
    files of L9b-1 and the command files of other slices)
  - `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`,
    `DIVERGENCES.md`, `spec/**`
  - every other entry of `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/support/mod.rs` (S1 owns no new support module, so no
    change is expected; any need is a spec issue first)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
  - No exception is expected for S1 (spec section 3).

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch; record baseline gzip size and R4 count.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Commands**
  - [ ] `dirname`, `printenv`, `whoami`, `hostname`, `clear`
    per spec sections 5.1-5.6, reusing `kernel/src/cmd/support/` helpers.
  - [ ] `COVERAGE_FEATURES.len()` stays 225 (`which` adds `-a` and `-s` on
    the follow-up branch `feat/l9b-s1b-which`).
  - [ ] Lot gate: `node tools/build.mjs` green; gzip delta at most 2600.
- [ ] **Lot 2 — Oracle cases**
  - [ ] Case files in `test/cases/l9b-s1/` per spec section 6.1 (`which`
    cases move to the follow-up with the command).
  - [ ] Record snapshots by running the parity recorder (black box).
  - [ ] `test/parity/l9b-s1.test.mjs` plus direct tests.
  - [ ] Lot gate: narrow `cargo test` and `node --test` green.
- [ ] **Lot N — Final validation**
  - [ ] Final build green; size and R4 deltas reported; `tmp/REPORT.md`.
  - [ ] Commits in the lane clone, bundle for the conductor.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
