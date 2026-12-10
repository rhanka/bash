# Feat: L6b-1 S4 history builtin

## Objective
Implement slice S4 of lot L6b-1 (`spec/lots/L6b-1.md` section 5.5): the `history`
builtin over the `BASH_HISTORY` JSON env var, with Room-1 oracle cases 32-35
recorded against just-bash 3.6.0 and strict parity replay.

## Scope / Guardrails
- Scope limited to the S4 allowed paths below.
- Branch work in worktree tmp/l6b1-s4-history; commits in tmp/lane-clone per
  the lane brief (bundle handoff, no push).
- Make-only workflow; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Slice budget: <= 1000 changed lines (hard cap 1500); every commit <= 150
  hand-written lines; core gzip delta reported (spec cap +700 B gzip).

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
    removed at slice exit, plus the V31 divergence kind entry)
  - `DIVERGENCES.md` (only the V31 row)
  - `test/cases/l6b1/history-empty.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-list.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-json.case.json` + `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1/history-clear.case.json` + `.snap.json` (Room 1, delegated)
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
  - `DIVERGENCES.md` except the single V31 row (lone-surrogate transport,
    registered at Room-1 recording per the lane brief)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none planned; any need stops the slice for a `BR06b1-EXn` exception
- **Exception process**:
  - Declare exception ID `BR06b1-EXn` in `## Feedback Loop` before touching any
    conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch `feat/l6b1-s4-history` from main.
  - [x] Baseline core gzip measured: 399401 B (raw 987484 B).
- [ ] **Lot 1 — Room 1 prerequisite (delegated by the lane brief)**
  - [ ] Record cases 32-35 with the black-box oracle adapter; no
    hand-crafted snapshots; no section 9 row covers S4, so no
    `DIVERGENCES.md` registration.
  - [ ] Add `pending-l6b1-s4` exclusions for cases 32-35.
- [ ] **Lot 2 — Implementation**
  - [ ] `history.rs` per spec section 5.5 plus >= 10 unit tests.
  - [ ] Dispatch arm, mod line, id 54 POST flip.
  - [ ] Parity test file; remove own pending entries.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; `make size` per the lane brief.
  - [ ] PR body = this `BRANCH.md` (conductor side); owner sign-off.
