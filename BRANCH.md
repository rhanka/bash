# Feat: L16c part A leaf commands (comm, join, column, fold, expand, unexpand)

## Objective
Add the six missing L16c part A leaf commands to the kernel with just-bash parity
(flags, errors, file and stdin handling), one file per command, reusing the L9b
support helpers (`Inputs`, line scanning, tab stops).

## Scope / Guardrails
- Scope limited to the six new command files, their shared support helpers, and
  the `l16ca` parity cases and test.
- Make-only workflow; branch work in worktree `tmp/l16c-a`.
- Commits via the lane clone by the conductor brief (no AI/agent attribution).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/comm.rs`
  - `kernel/src/cmd/join.rs`
  - `kernel/src/cmd/column.rs`
  - `kernel/src/cmd/fold.rs`
  - `kernel/src/cmd/expand.rs`
  - `kernel/src/cmd/unexpand.rs`
  - `kernel/src/cmd/support/**`
  - `kernel/src/cmd/mod.rs` (coverage-feature count in its registry test only)
  - `test/cases/l16ca/**`
  - `test/parity/l16ca.test.mjs`
  - `test/parity/exclusions.json` (only for a justified divergence row)
  - `test/l2.test.mjs` (coverage-feature count and flag list only)
  - `DIVERGENCES.md` (only for a justified divergence row)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/build.rs`
  - `host/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Exception `L16CA-EX1`: regenerate the `COVERAGE_BY_NAME` sorted-index table in `kernel/src/cmd/mod.rs` beyond the registry-test count allowance. Reason: merging `origin/main` brought a binary-search coverage lookup whose hardcoded 225-entry table predates this branch's 23 new flag features (248 total); without regeneration, coverage lookups for pre-existing features return wrong ids. Impact: table entries only, no behaviour change beyond restoring the lookup. Rollback: revert the regeneration commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch `feat/l16c-a`; confirm none of the six commands exists.
  - [x] Probe just-bash as a black box (oracle cases) for flags, errors and algorithms.
  - [x] Baseline size: gzip(core wasm) and R4 panic-site count recorded.
- [ ] **Lot 1 — Shared support**
  - [ ] Line scanner over `Inputs`, first-failure and ENOENT reporting, tab-stop parsing.
  - [ ] Lot gate: cargo test for touched modules.
- [ ] **Lot 2 — fold, expand, unexpand**
  - [ ] One file each with flag tables; parity cases recorded from the oracle.
- [ ] **Lot 3 — comm, join, column**
  - [ ] One file each with flag tables; parity cases recorded from the oracle.
- [ ] **Lot 4 — Final validation**
  - [ ] `node tools/build.mjs`; narrow tests (cargo test touched modules, `node --test test/parity/l16ca.test.mjs`).
  - [ ] Size delta and R4 delta reported; bundle for the conductor.
