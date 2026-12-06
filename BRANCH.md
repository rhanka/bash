# test: L9a-1 oracle snapshots (Room 1)

## Objective
L9a-1 oracle snapshots (Room 1)

## Scope / Guardrails
- Scope limited to `test/cases/l9a1/**`, `BRANCH.md`, and `.track/**`.
- Make-only workflow; branch work in worktree `tmp/l9a1-oracle`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/cases/l9a1/**`
  - `BRANCH.md`
  - `.track/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9a1-oracle` and `harness check scope`.
  - [x] Confirm scope boundaries (no exceptions needed).
- [x] **Lot 1 — L9a-1 case files and oracle snapshots**
  - [x] Write all 161 case files under `test/cases/l9a1/` covering S1..S4 and Group D.
  - [x] Record snapshots with `tools/parity-record.mjs` against `adapter-just-bash.mjs`.
  - [x] Lot gate: `node tools/parity-record.mjs --check` + `node --test test/parity/harness.test.mjs`.
- [x] **Lot 2 — Handover**
  - [x] Write `oracle-l9a1-commits.json` and `oracle-l9a1-report.md`.
