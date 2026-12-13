# Chore: merge `origin/main` into L6a-2 and raise the core cap for `unset`

## Objective
Merge `origin/main` (90 commits, including the merged L6b-1 `let`/`getopts` slice #128) into
`feat/l6a-2`, keeping both intents where the two sides touch the same files, then carry the 4 KiB
core size raise that the `unset` slice needs and re-validate the branch.

## Scope / Guardrails
- Scope limited to the merge resolution, the size-budget raise and the `BRANCH.md` lifecycle.
- Branch work in worktree `tmp/l6a-2` on `feat/l6a-2`; commits land through a local clone bundle (conductor fetches).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- No behaviour change: the merge keeps our `unset` semantics and main's `let`/`getopts` semantics.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/vars.rs`, `kernel/src/fiber/scope.rs`, `kernel/src/fiber/vm.rs` (merge resolution only)
  - `DIVERGENCES.md` (rows `V54`-`V57` only, renumbered off main's `V48`-`V53`)
  - `test/cases/l6a/**` (divergence ids and their re-recorded snapshots)
  - `test/parity/l6a.test.mjs`, `test/parity/exclusions.json` (both sides kept, ids renumbered)
  - `size-budget.json` (caps and the `01M9NE8ZMEMYXJ4A9C142PR4E5` raise record)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `harness/**`
  - `kernel/src/**` other than the three merge-resolution files above
  - `test/cases/**` outside `test/cases/l6a/**`, `test/parity/*.test.mjs` other than `l6a.test.mjs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/unset.rs`, `kernel/src/fiber/decl.rs`, `kernel/src/util.rs` (only if the merged
    kernel plumbing forces an adaptation; no semantic change)
- **Exception process**:
  - Declare exception ID `BR06a2M-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- None open: the merge resolution and the size raise are both owner-authorized by the lane brief.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Branch `feat/l6a-2`, merge base `ba090cfa56`, shared cargo target through `dist/target`.
  - [x] Pre-merge core gzip 519,672; gate R4 count 3489/3599.
- [x] **Lot 1 — Merge `origin/main`**
  - [x] `kernel/src/fiber/vars.rs`: main's comment plus the `seen_env` funnel, so the reveal marker stays.
  - [x] Rows moved to `V54`-`V57` and followed into the case files, their four re-recorded snapshots,
    the exclusions and the parity titles.
  - [x] `test/parity/exclusions.json`: main's rows and categories kept beside ours.
- [x] **Lot 2 — Size budget raise**
  - [x] core 552407 -> 556503, p-total 664682 -> 668778, p-cold 575652 -> 579748; record and id appended.
  - [x] `node --test test/size-gate.test.mjs`: 71/71.
- [x] **Lot 3 — Validation**
  - [x] Build green; core gzip 521,423 of the 556,503 cap; eager 22,403, lazy 9,517, p-cold 543,826,
    p-total 632,843.
  - [x] `cargo test --workspace` 891 passed; `--features test-commands` 884 passed; no failure.
  - [x] `l6a` parity 30 passed / 9 excluded; `l6b1-s1,s2,s4,s6` 121 passed / 45 excluded; no failure.
  - [x] R4 merge delta 0: the gate count is 3489/3599 on both sides of the merge.
- [x] **Lot N — Final validation**
  - [x] Bundle written to `tmp/lane.bundle`.
  - [x] `BRANCH.md` removed in the last commit before merge.
