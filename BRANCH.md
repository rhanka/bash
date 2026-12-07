# feat: SZ-0a size budget and gate

## Objective
Add the SZ size gate in force: `size-budget.json`, `tools/size-gate.mjs`, the named
build, the summary table, the ratchet, and the raise and base-commit rules (spec/lots/SZ.md
§8.1, §8.2, §9 row SZ-0a, G-0). The gate runs inside `make check` and therefore in CI.

## Scope / Guardrails
- Scope limited to the size gate and its tests.
- Make-only workflow; branch work in worktree `tmp/sz-0a`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero new dependency (`dependencies` stays empty; no `devDependencies` added).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `tools/wasm-sections.mjs`
  - `test/size-gate.test.mjs`
  - `BRANCH.md`
  - `tmp/sz-0a-report.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - *(none)*
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR77-EX1` (Makefile, forbidden path): add a `size` target that builds the
  names-preserving kernel core and runs `node tools/size-gate.mjs`, and wire it into
  `check` after `build` so the gate runs in `make check` and in CI (which runs
  `make check`). Reason: SZ.md §8.2 requires the size job inside `make check`.
  Impact: `check` fails on any cap breach, ratchet due, raise violation, or rule-count
  regression. Rollback: drop the `size` dependency from `check`.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-0a` and branch `build/sz-0a`.
  - [x] Declare `BR77-EX1` for the Makefile `size` target.
- [ ] **Lot 1 — Budget and gate**
  - [ ] `size-budget.json` with the §2 tree, base-commit caps, rule ceilings, classes.
  - [ ] `tools/wasm-sections.mjs` (adapted section/function-name parser, node built-ins).
  - [ ] `tools/size-gate.mjs`: measure, summary table, caps, ratchet, raise, base-commit.
  - [ ] Makefile `size` target wired into `check` (BR77-EX1).
  - [ ] Lot gate: `make commit` per-commit limits; no AI attribution.
- [ ] **Lot 2 — Tests**
  - [ ] `test/size-gate.test.mjs` (node:test), incl. a cap-breach failure case.
  - [ ] `node --test` on the new test file.
- [ ] **Lot N — Final validation**
  - [ ] `make check` (conductor; not run on this machine per lane rules).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
