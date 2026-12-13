# Fix: L6a-3 review round 2 (PR #145)

## Objective
Close the single blocking finding of the round-2 review of slice L6a-3: a failure returned by an
implemented wrapper builtin (`exec builtin nosuch`) was treated as an `exec` resolution failure, so
the shell continued under `shopt -s execfail` and fired the replaced scope's `EXIT` trap.

## Scope / Guardrails
- Scope limited to the `exec` wrapper dispatch, the L6a test suites and one new oracle case.
- Branch work in worktree `tmp/l6a-3` on `feat/l6a-3`; commits land through a local clone bundle
  (the conductor fetches it).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- No behaviour change beyond the `builtin` wrapper result: `exec cmd` resolution failures keep
  Case B (`execfail`, `EXIT` on failure), and cases 01-70 keep their recorded semantics.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/vm.rs`, `kernel/src/fiber/dispatch_tests.rs`
  - `test/parity/l6a.test.mjs`
  - `test/cases/l6a/71-*` (case and snapshot pair)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `wit/**`, `harness/**`
  - `kernel/src/**` other than the two files listed above
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (V64 gains the wrapper-builtin sentence and Case 71), `spec/lots/L6a.md` (same
    reason, never to relax a recorded behaviour)
- **Exception process**:
  - Declare exception ID `BR145R2-EXn` in `## Feedback Loop` before touching a conditional or
    forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Open: none. The round-1 findings stay closed by cases 67-70; this round takes the blocking finding
  only. The reference engine never replaces the scope on `exec` (V64), so case 71 is recorded as a
  divergence and the replacement contract is pinned by direct assertions instead.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l6a-3` on `feat/l6a-3` (PR #145); shared cargo target through `dist/target`.
  - [x] Baseline measured on the branch head before the change.
- [x] **Lot 1 — Oracle case 71**
  - [x] `exec builtin nosuch` under `execfail`, without it, in a subshell, `exec command nosuch`,
    `exec builtin echo ok`, recorded with the black-box adapter (V64 divergence).
- [x] **Lot 2 — Wrapper result replaces the scope**
  - [x] `dispatch`: a `builtin`-only failure pushes `Frame::ExecEnd` instead of
    `exec_resolution_failure`, so the scope unwinds with the builtin's status and no traps.
  - [x] Three `dispatch_case!` rows: missing builtin, `execfail`, unimplemented builtin.
- [ ] **Lot 3 — Final validation**
  - [ ] `node tools/build.mjs` green; narrow `cargo test` and `node --test test/parity/l6a.test.mjs`.
  - [ ] `origin/main` merged; `make size`: every cap and every named rule passes (R6 at most 21,
    R10 at most 266).
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
