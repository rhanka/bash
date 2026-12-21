# Fix: repair the memory suite stale-lock test broken by the ceiling harness change

## Objective
PR #371 CI fails: `test/mem-native-perf.test.mjs` "native timing and wasm allocator builds reject an
outdated Cargo.lock" copies `kernel/Cargo.toml` into a scratch workspace that only creates
`kernel/tests/perf.rs`. The branch's new `[[test]] name = "ceiling"` section makes cargo reject the
manifest at parse time ("can't find `ceiling` test at `tests/ceiling.rs`") before the `--locked`
check runs, so the expected lock error never appears. Merge origin/main, then make the scratch
workspace manifest-valid so the stale-lock assertion is exercised again, keeping the deterministic
ceiling test (`harness = false`) intact.

## Scope / Guardrails
- Scope limited to `test/mem-native-perf.test.mjs` (scratch workspace fixture) and this `BRANCH.md`.
- `kernel/src/**`, `kernel/Cargo.toml`, `kernel/tests/ceiling.rs` are forbidden: the deterministic
  ceiling test must keep working unchanged.
- Make-only workflow; branch work in worktree `tmp/fix-371` (commits in `tmp/lane-clone`).
- Commits with author/committer `Fabien Antoine <fabien.antoine@m4x.org>`; no AI/agent attribution.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/mem-native-perf.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/src/**`
  - `kernel/Cargo.toml`
  - `kernel/tests/**`
  - `Cargo.lock`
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
  - [x] Confirm worktree `tmp/fix-371`, `tmp/lane-clone`, shared cargo target symlinks.
  - [x] Reproduce the CI failure locally; root cause = manifest parse error in the scratch workspace.
  - [x] Merge origin/main (merge commit, no conflicts).
  - [x] No `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Fix the scratch workspace fixture**
  - [ ] Add the missing `kernel/tests/ceiling.rs` placeholder so the copied manifest parses.
  - [ ] Lot gate: `node --test test/mem-native-perf.test.mjs` passes (both tests).
- [ ] **Lot 2 — Prove the ceiling test is still deterministic**
  - [ ] `cargo test -p sentropic-bash-kernel --test ceiling` passes 100 consecutive runs.
- [ ] **Lot 3 — Final validation**
  - [ ] `node tools/build.mjs` builds; report wasm gzip size and R4 panic-site delta.
  - [ ] Remove `BRANCH.md` in the last commit; write bundle `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
