# test: L5 oracle snapshots (Room 1)

## Objective
L5 oracle snapshots (Room 1)

## Scope / Guardrails
- Scope limited to `test/cases/l5/**`, `BRANCH.md`, and `.track/**`.
- Make-only workflow; branch work in worktree `tmp/l5-oracle` (`test/l5-oracle`).
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `test/cases/l5/**`
  - `BRANCH.md`
  - `.track/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `LICENSE`
  - `.githooks/**`
  - `.github/workflows/**`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l5-oracle` and branch scope.
  - [x] Confirm scope boundaries (`test/cases/l5/**`, `BRANCH.md`, `.track/**`).
- [x] **Lot 1 — L5 oracle cases and snapshots**
  - [x] Write all L5 §6 case files under `test/cases/l5/` with spec case numbers.
  - [x] Record snapshots against `just-bash@3.6.0` and confirm `--check` stability.
  - [x] Lot gate: replay suites (`node --test`) + `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD`
- [x] **Lot 2 — Final validation**
  - [x] Replay suites (`node --test`) + `harness check scope`
  - [x] Write `oracle-l5-commits.json` and `oracle-l5-report.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
