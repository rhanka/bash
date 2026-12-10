# feat: L9b slice S1b — which follow-up

## Objective
Build the `which` slice moved out of PR #105 (feat/l9b-s1-arg-env) so that
slice stays inside its 2600-byte gzip stop line: apply `tmp/which.patch`
from the parent lane onto this base, record and pass its oracle cases, and
prove the Group D row `P-L9b-3`. Behaviour authority: `spec/lots/L9b.md`
sections 5.3, 5.33, 5.34, 6.1 and 2.3 (slice stop lines), plus errata
E1, E6-E8 for S1 on `main`.

## Scope / Guardrails
- Scope limited to slice S1b allowed paths below; stacked on
  `feat/l9b-s1-arg-env` (PR #105), branch `feat/l9b-s1b-which`.
- Make-only workflow; branch work in worktree `tmp/l9b-s1b`.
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
- Size budget for S1b: the `which` share of the S1 cap (2600 gzip bytes
  over the pre-S1 base for all six commands; this follow-up reports its own
  delta against the S1 base). At most 1200 hand-written changed lines
  including tests and cases (recorded snapshots excluded).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_BY_NAME` table and the
    `COVERAGE_FEATURES.len()` literal: 225 -> 227, spec section 2.4 item 1)
  - `kernel/src/cmd/which.rs`
  - `test/cases/l9b-s1/**` (only the `which` cases 02, 10-14, 19, 25, the
    `which` step of 01-help and 18-pipeline, and the Group D step of
    17-cwd-relative)
  - `test/parity/l9b-s1.test.mjs` (only the `P-L9b-3` and direct-only
    exclusions of this slice)
  - `test/l9b-s1-direct.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only the
    `getCommandNames()` / `coverageFeatures()` registry assertions of
    spec section 2.4 item 4)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`
  - every other file of `kernel/src/cmd/` (in particular the `support/`
    files and the S1 command files dirname/printenv/whoami/hostname/clear)
  - `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`,
    `DIVERGENCES.md`, `spec/**`
  - `test/parity/exclusions.json` (read-only for lanes, erratum E2)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/support/mod.rs` (no change expected for S1b)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
  - No exception is expected for S1b (spec section 3).

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch; record baseline gzip size and R4 count.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Command**
  - [ ] `which` per spec section 5.3, reusing `kernel/src/cmd/support/`
    helpers; `COVERAGE_FEATURES.len()` 225 -> 227.
  - [ ] Lot gate: `node tools/build.mjs` green; gzip delta reported.
- [ ] **Lot 2 — Oracle cases**
  - [ ] Case files in `test/cases/l9b-s1/` per spec section 6.1 rows
    02, 10-14, 17, 19, 25 (plus 01-help and 18-pipeline `which` steps).
  - [ ] Record snapshots by running the parity recorder (black box).
  - [ ] `test/parity/l9b-s1.test.mjs` exclusions plus direct tests
    (Group D `P-L9b-3` exact triples and final fs, negative controls).
  - [ ] Lot gate: narrow `cargo test` and `node --test` green.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; size gate passes except the
    no-growth-over-base rule (delta reported, no signed raise yet).
  - [ ] Final build green; size and R4 deltas reported; `tmp/REPORT.md`.
  - [ ] Commits in the lane clone, bundle for the conductor.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
