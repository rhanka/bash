# Feat: L6b-1 S4 history builtin

## Objective
Implement slice S4 of lot L6b-1 (`spec/lots/L6b-1.md` section 5.5): the `history`
builtin over the `BASH_HISTORY` JSON env var, with Room-1 oracle cases 32-35
recorded against just-bash 3.6.0 and strict parity replay. Fix round for
review 129 R1: single-pass span collection, shared UTF-8 push, UTF-16 unit
indexing for top-level strings, and registered divergences V42-V44.

## Scope / Guardrails
- Scope limited to the S4 allowed paths below.
- Branch work in worktree tmp/l6b1-s4-history; commits in tmp/lane-clone per
  the lane brief (bundle handoff, no push).
- Make-only workflow; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Slice budget: <= 1000 changed lines (hard cap 1500); every commit <= 150
  hand-written lines; report raw and gzip core deltas. The owner's December
  11 decision sets slice caps at measured size plus 10%.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/history.rs`
  - `kernel/src/fiber/history_tests.rs`
  - `kernel/src/fiber/vm.rs` (only the `history` dispatch arm)
  - `kernel/src/fiber.rs` (only one `mod history;` line)
  - `kernel/src/fiber/builtins.rs` (only the id 54 EXT -> POST flag)
  - `test/parity/l6b1-s4.test.mjs`
  - `test/parity/exclusions.json` (Room-1 pending entries for cases 32-35,
    removed at slice exit, plus the V42/V43/V44 divergence kind entries)
  - `DIVERGENCES.md` (only the V42, V43 and V44 rows)
  - `test/cases/l6b1/history-empty.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-list.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-json.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-clear.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-depth.case.json` + `.snap.json` (fix round, V43)
  - `test/cases/l6b1/history-astral-string.case.json` + `.snap.json` (fix round, V42)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/cmd/**`, `kernel/src/fiber/syntax/**`, `kernel/src/mem/**`
  - `kernel/src/fiber.rs` beyond the one mod line, `host/**`, `wit/**`,
    `tools/**`, `harness/**`, `size-budget.json`, `kernel/src/limits.rs`,
    `kernel/build.rs`, `kernel/src/cmd/mod.rs`
  - `DIVERGENCES.md` except the V42, V43 and V44 rows
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/xform.rs` (one-line visibility exception below only)
- **Exception process**:
  - Declare exception ID `BR06b1-EXn` in `## Feedback Loop` before touching any
    conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
  - `BR06b1-EX1` (`kernel/src/fiber/xform.rs`): `push_char` becomes
    `pub(super)` so `history.rs` reuses the shared UTF-8 encoder instead of a
    hand-rolled copy (review 129 size saving 3). Impact: +0 lines of logic,
    deletes 17 lines in `history.rs`. Rollback: restore the private copy in
    `history.rs` and revert the visibility line.

## Feedback Loop
- Review 129 R3 confirms that all behavioral blockers are closed. The conductor
  approval of scope exception `BR06b1-EX1` is pending.
- Review 129 R4 confirms that there are no behavioral blockers. Its sole
  blocking finding is the pending conductor approval of `BR06b1-EX1`.
- Review 129 R5 identifies `BR06b1-EX1` as the sole blocker. The R5 lane
  brief covers behavioral findings, and R5 identifies none. Conductor
  approval remains pending.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch `feat/l6b1-s4-history` from main.
  - [x] Baseline core gzip measured: 399401 B (raw 987484 B).
- [x] **Lot 1 — Room 1 prerequisite (delegated by the lane brief)**
  - [x] Record cases 32-35 with the black-box oracle adapter; no
    hand-crafted snapshots. Snapshot-forced registrations: V42 (lone
    surrogates), V43 (scanner depth cap), V44 (dropped flag coverage hits).
  - [x] Add `pending-l6b1-s4` exclusions for cases 32-35 (removed at exit).
- [x] **Lot 2 — Implementation**
  - [x] `history.rs` per spec section 5.5 plus >= 10 unit tests (15 tests).
  - [x] Dispatch arm, mod line, id 54 POST flip.
  - [x] Parity test file; remove own pending entries.
- [x] **Lot 3 — Review 129 R1 fix round**
  - [x] One-pass span collection (`collect_spans`); shared `push_char`.
  - [x] Top-level strings indexed by UTF-16 unit (oracle case recorded).
  - [x] Register V43 depth cap and V44 coverage drops; renumber V31 to V42.
- [x] **Lot 4 — Review 129 R2 fix round**
  - [x] Limit replay to the six S4 cases and assert V44 coverage counts per case.
- [x] **Lot 5 — Review 129 R3 behavior scope**
  - [x] Confirm the review identifies no remaining behavioral blocker.
- [x] **Lot 6 — Review 129 R4 behavior scope**
  - [x] Merge `origin/main` with the owner's slice-cap amendment (PR #139).
  - [x] Confirm the review identifies no remaining behavioral blocker.
- [x] **Lot 7 — Review 129 R5 behavior scope**
  - [x] Confirm fetched `origin/main` is already merged.
  - [x] Record the review outcome in the branch scope.
- [x] **Lot N — Final validation**
  - [x] Merge `origin/main`; `make size` run: all caps and r1-r10 pass, the
    no-growth rows report +2895 B gzip, which needs a conductor raise.
  - [ ] PR body = this `BRANCH.md` (conductor side); owner sign-off.
