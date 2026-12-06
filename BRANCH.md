# test: L9b-1 oracle snapshots (Room 1)

## Objective
L9b-1 oracle snapshots (Room 1)

## Scope / Guardrails
- Scope limited to `test/cases/l9b1/**`, `BRANCH.md`, and `.track/**`.
- Make-only workflow; branch work in worktree `tmp/l9b1-oracle`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/cases/l9b1/**`
  - `BRANCH.md`
  - `.track/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b1-oracle` (`harness check scope` unavailable: `@sentropic/harness` binary target missing on host).
  - [x] Confirm scope boundaries (`test/cases/l9b1/**`, `BRANCH.md`, `.track/**`).
- [x] **Lot 1 — L9b-1 oracle cases and snapshots**
  - [x] Write 64 case files under `test/cases/l9b1/` per `spec/lots/L9b-1.md` section 6 (groups A to E).
  - [x] Record snapshots against `just-bash@3.6.0` via `tools/parity-record.mjs`.
  - [x] Verify `parity-record --check` and harness validation tests (`node --test test/parity/harness.test.mjs test/parity/l10a.test.mjs`).
- [x] **Lot 2 — Final report & commit plan**
  - [x] Write commit plan and oracle report.
