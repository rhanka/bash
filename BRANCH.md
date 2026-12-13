# Chore: merge `origin/main` (sed S1 #159) into L6a-2 and keep the `unset` raise

## Objective
Merge `origin/main` (the merged sed slice S1 #159) into `feat/l6a-2`, keeping both intents where the
two sides touch the same files: main keeps the sed divergence rows `V54`-`V59`, so the four `unset`
rows move to `V60`-`V63` and keep their content. Then re-apply the 4 KiB core raise that the `unset`
slice needs and re-validate the branch.

## Scope / Guardrails
- Scope limited to the merge resolution, the divergence renumbering, the size-budget raise and the
  `BRANCH.md` lifecycle.
- Branch work in worktree `tmp/l6a-2` on `feat/l6a-2`; commits land through a local clone bundle
  (the conductor fetches it).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- No behaviour change: the merge keeps our `unset` semantics and main's `sed` semantics.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `DIVERGENCES.md` (rows `V60`-`V63`, renumbered off main's `V54`-`V59`)
  - `test/cases/l6a/**` (divergence ids and their re-recorded snapshots)
  - `test/parity/l6a.test.mjs`, `test/parity/exclusions.json` (both sides kept, ids renumbered)
  - `size-budget.json` (caps and the `01M9NE8ZMEMYXJ4A9C142PR4E5` raise record)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `harness/**`
  - `kernel/src/**` (merge resolution only, and only where main and this branch genuinely collide)
  - `test/cases/**` outside `test/cases/l6a/**`, `test/parity/*.test.mjs` other than `l6a.test.mjs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/**`, `kernel/src/cmd/support/**` (only if the merged kernel plumbing forces an
    adaptation; no semantic change)
- **Exception process**:
  - Declare exception ID `BR06a2N-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- None open: the merge resolution and the size raise are both owner-authorized by the lane brief.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Branch `feat/l6a-2` at `24f17a07`, merge target `origin/main` at `5353faa9`; shared cargo
    target through `dist/target`.
- [x] **Lot 1 — Merge `origin/main`**
  - [x] `DIVERGENCES.md`: main's `V54`-`V59` (sed) kept, the four `unset` rows to `V60`-`V63`.
  - [x] Ids followed into the four case files, their re-recorded snapshots, the exclusions and the
    parity titles; no main sed reference touched.
  - [x] `size-budget.json`: main's caps plus 4096 on core, p-total and p-cold, the
    `01M9NE8ZMEMYXJ4A9C142PR4E5` record appended and its id appended to `raiseHistory`.
- [x] **Lot 2 — Validation**
  - [x] `node tools/build.mjs` green; kernel `cargo test --workspace` 902 passed, `test-commands`
    895 passed, both 0 failed.
  - [x] Parity 0 failed: `l6a` 18 passed / 9 excluded, `l6b1` s1 34/15, s2 34/15, s4 6/0, s6 34/15,
    `l13-s1` 33 passed / 7 excluded; `node --test test/size-gate.test.mjs` 71/71.
  - [x] Sizes: core gzip 533,288 of the 570,839 cap (pre-merge branch 521,423), eager 22,405 of
    23,501, lazy 9,517 of 9,530, p-cold 555,693 of 594,340, p-total 570,210 of 683,370.
  - [x] R4 panic sites 3,511 of the 3,599 ceiling: the sed slice adds 22, this branch 15 (all in
    `kernel/src/fiber/unset_tests.rs`).
- [x] **Lot N — Final validation**
  - [x] Bundle written to `tmp/lane.bundle`; remove `BRANCH.md` in the last commit before merge.
