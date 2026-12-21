# PR 5: Review round-1 fixes for companion data utilities (dd, xxd, shuf)

## Objective
Fix all blocking findings (B1-B4) from round-1 review of PR #375 against host
GNU `dd` and `xxd`, add regression tests for each finding, and document the
PR 5 commands and intentional divergences in `packages/bash-companion/README.md`.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Branch work in worktree `tmp/fix-375`, commits in `tmp/lane-clone`.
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
- [x] **Lot 0 — Merge origin/main and constraints**
  - [x] Merge `origin/main` into `feat/companion-data` and update companion command list tests.
  - [x] Confirm scope boundaries (`packages/bash-companion/**`, `test/companion*.test.mjs`).
- [ ] **Lot 1 — Fix blocking findings B1-B4**
  - [ ] B1: Preserve leading bytes on `dd of=existing seek=N` without `conv=notrunc`.
  - [ ] B2: Emit C include wrapper on `xxd -i -n NAME` for stdin.
  - [ ] B3: Emit single line on `xxd -p -c 0`.
  - [ ] B4: Format negative `xxd -o` offset as 16-digit 64-bit two's complement hex.
- [ ] **Lot 2 — Document PR 5 and intentional divergences**
  - [ ] Add PR 5 section to `packages/bash-companion/README.md`.
- [ ] **Lot 3 — Final validation**
  - [ ] Run `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`.
  - [ ] Confirm PR changed lines <= 1,000 excluding `BRANCH.md`.
  - [ ] Remove `BRANCH.md` in the final commit.
