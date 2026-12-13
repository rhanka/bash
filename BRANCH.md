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
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm the branch, the merge base and the shared cargo target.
  - [ ] Record the pre-merge core gzip and the R4 panic-site count.
- [ ] **Lot 1 — Merge `origin/main`**
  - [ ] Resolve `kernel/src/fiber/vars.rs` keeping the `unset` reveal marker and main's `let` edits.
  - [ ] Renumber our divergence rows to `V54`-`V57` (main owns `V48`-`V53`) and follow the ids into
    the case files, their snapshots, the exclusions and the parity titles.
  - [ ] Keep both exclusion sets in `test/parity/exclusions.json`.
- [ ] **Lot 2 — Size budget raise**
  - [ ] `core`, `p-total`, `p-cold` caps = main caps + 4096; append the raise record and its id.
  - [ ] `node --test test/size-gate.test.mjs`.
- [ ] **Lot 3 — Validation**
  - [ ] `node tools/build.mjs`, kernel cargo tests, L6a and L6b-1 parity suites.
  - [ ] Gzip and R4 deltas recorded in the lane report.
- [ ] **Lot N — Final validation**
  - [ ] Release build green; bundle written to `tmp/lane.bundle`.
  - [ ] Remove `BRANCH.md` in the last commit before merge.
