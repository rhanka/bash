# PR 5: Companion binary and data utilities (dd, xxd, shuf)

## Objective
Add the binary and data utilities `dd`, `xxd`, and `shuf` to the optional
`@sentropic/bash-companion` package as lazy, untrusted (`trusted: false`)
`LazyCommand` descriptors, wired into `packages/bash-companion/src/utils/index.js`
and `src/index.js`, with `node:test` coverage per option and error path.
Core stays byte-identical.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in worktree `tmp/companion-data`, commits in `tmp/lane-clone`.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none declared
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/companion-data` and scope boundaries.
  - [x] Review prior work in `tmp/lane-clone-old`.
- [ ] **Lot 1 — Implement dd, xxd, shuf and wire registry**
  - [ ] `packages/bash-companion/src/utils/dd.js`
  - [ ] `packages/bash-companion/src/utils/xxd.js`
  - [ ] `packages/bash-companion/src/utils/shuf.js`
  - [ ] Wire into `packages/bash-companion/src/utils/index.js` and update PR 1/4 name lists
- [ ] **Lot 2 — Tests and registration checks**
  - [ ] `packages/bash-companion/test/utils-data.test.mjs`
  - [ ] `test/companion-pr5.test.mjs`
- [ ] **Lot 3 — Final validation**
  - [ ] `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`
  - [ ] `node tools/build.mjs` and `node --test test/l1b-exec.test.mjs`
  - [ ] Verify core wasm gzip size and R4 panic-site count unchanged (0 B / 0 delta)
  - [ ] Remove `BRANCH.md` in the final commit
