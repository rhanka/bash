# Fix: unpin companion tests from exact core wasm bytes

## Objective
The companion tests pin the exact core wasm length and SHA-256, so every legitimate
kernel PR fails CI. Replace those pins with checks that do not depend on the kernel
bytes: the companion package imports nothing from kernel/ or dist/js/kernel, does not
modify size-budget.json, and the built package loads and runs a trivial script with
the companion registered.

## Scope / Guardrails
- Scope limited to test/companion*.test.mjs and packages/bash-companion/test/**.
- Tests only; no kernel, tool, or budget changes.
- Make-only workflow; branch work in worktree `tmp/unpin`.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/companion*.test.mjs`
  - `packages/bash-companion/test/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `tools/**`
  - `size-budget.json`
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
  - [x] Confirm worktree `tmp/unpin` and scope boundaries.
  - [x] No exceptions needed: changes stay inside the allowed paths.
- [ ] **Lot 1 — Replace wasm byte pins**
  - [ ] Replace the exact length/SHA-256 assertions in test/companion-pr1.test.mjs and
        test/companion-pr4.test.mjs with kernel-byte-independent checks.
  - [ ] Lot gate: `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`.
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs` still succeeds; narrow tests green.
  - [ ] Remove `BRANCH.md` in the last commit before merge.
