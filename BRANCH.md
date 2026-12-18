# SZ-BC2 B0 — Freeze the command parity baseline

## Objective
Pin the first 82-command release with opt-in curl on main after #309.
Measure the browser graph and retire verified unused gzip allowances.

## Scope / Guardrails
- Work on `feat/szbc2-b0` in `tmp/szbc2-b0` with commits in its local clone.
- Use shared release targets and the existing size judge. Preserve both raise arrays.
- Limit each commit to 150 changed lines and the branch diff to 450.
- Use selective staging and the commit hook. All text is in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `spec/lots/SZ-BC2-B0.md`
  - `size-budget.json` for measured leaf caps and derived sums
- **Forbidden Paths (must not change in this branch)**
  - `kernel/**`, `host/**`, `packages/**`, `test/**`, `tools/**`, `bench/**`, `.track/**`
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception)**
  - All other tracked paths
- **Exception process**
  - Record BR312-EXn with reason, impact and rollback in the feedback loop first.

## Feedback Loop
No exceptions declared.

## Plan / Todo (lot-based)
1. Verify the registry, reference fixtures, divergence ids and tool pins.
2. Measure the browser graph, named bodies and optimized module inventory.
3. Freeze the decision ledger, lower verified slack and check parent sums.
4. Repeat the release build, compare shipped bytes and run size and parity checks.
