# Fix: deflake the ceiling integration test

## Objective
`kernel/tests/ceiling.rs` fails intermittently in CI at line 85 (`assert_eq!(after.used, before.used)`):
the process-global allocator counters (`USED`, `HIGH_WATER`) are shared by every thread of the test
binary, so any allocation outside the test body during the measured window changes the observed
value. Find the nondeterminism, fix the test without weakening what it checks or touching
`kernel/src`, and prove stability with 500 consecutive passing runs under the default thread count.

## Scope / Guardrails
- Scope limited to `kernel/tests/ceiling.rs` and the allocator test helpers it uses (`kernel/tests/common/mod.rs`).
- `kernel/src/**` is forbidden: the fix is test-side only.
- Make-only workflow; branch work in worktree `tmp/deflake` (commits in `tmp/lane-clone`).
- Commits with author/committer `Fabien Antoine <fabien.antoine@m4x.org>`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/Cargo.toml`
  - `kernel/tests/ceiling.rs`
  - `kernel/tests/common/mod.rs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/src/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/deflake`, `tmp/lane-clone`, and scope boundaries (this file).
  - [x] No `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Reproduce and diagnose**
  - [ ] Build the ceiling test binary once using the shared cargo target.
  - [ ] Run it 200 times with `--test-threads=1` and 200 times with the default thread count.
  - [ ] Identify the exact source of nondeterminism in `kernel/tests/ceiling.rs`.
- [ ] **Lot 2 — Fix**
  - [ ] Fix `kernel/tests/ceiling.rs` without weakening assertions and without modifying `kernel/src`.
  - [ ] Lot gate: `cargo test -p sentropic-bash-kernel --test ceiling` passes.
- [ ] **Lot 3 — Prove**
  - [ ] Run 500 consecutive passing runs under the default thread count.
  - [ ] Verify `node tools/build.mjs` builds and report wasm gzip size delta and R4 panic-site delta.
- [ ] **Lot N — Final validation**
  - [ ] Remove `BRANCH.md` in the last commit; write bundle `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
