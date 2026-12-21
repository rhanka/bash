# Chore: Parity exclusions hygiene

## Objective
Remove stale `V39`/`V40` entries from `test/parity/exclusions.json` and drop redundant exclusions for `l6a/51-div-cap-read-mapfile-rollback` (`V98`) and `l6b1/test-file-symlink` (`pending-fs-fixture`) only if both pass strictly without them. Zero kernel changes, zero size growth.

## Scope / Guardrails
- Scope limited to parity exclusion hygiene in `test/parity/exclusions.json`.
- Branch work in worktree `tmp/parity-hygiene`; commits in `tmp/lane-clone` per lane instructions.
- Commits atomic, <= 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Do not touch `DIVERGENCES.md` rows `V126`-`V128`, `V35`/`V37`/`V38`/`V41`/`V110`, `l9a1-s2`, or `l14a-s6-fix`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/parity/exclusions.json`
  - `test/cases/l6a/51-div-cap-read-mapfile-rollback.case.json` (only if `V98` retirement requires clearing its divergence tag)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
  - `kernel/**`
  - `DIVERGENCES.md`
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
  - [x] Confirm worktree and branch `chore/parity-exclusions-hygiene` from `origin/main`.
  - [x] Confirm scope boundaries; no exceptions needed.
- [ ] **Lot 1 — Exclusions hygiene**
  - [ ] Confirm `V39`/`V40` absent from `DIVERGENCES.md` and unreferenced by cases; remove them.
  - [ ] Verify `l6a/51` (`V98`) and `l6b1/test-file-symlink` pass strictly without exclusions; remove redundant entries only on strict pass.
  - [ ] Lot gate: build + `node tools/run-tests.mjs parity` (0 failed, fewer skips) + attribution check.
- [ ] **Lot N — Final validation**
  - [ ] Diff <= 150 lines excluding `BRANCH.md`; zero kernel/size changes.
  - [ ] Remove `BRANCH.md` in the last commit before merge.
