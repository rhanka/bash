# SZ-BC2 B0 — Command parity baseline

## Objective
Pin parity at #309. Measure the current merge base and calculate possible cap reductions without changing the budget.

## Scope / Guardrails
Use the shared release targets and existing judges. Limit each commit to 150 changed lines and the branch diff to 450.

## Branch Scope Boundaries
- **Allowed Paths** — `BRANCH.md`, `spec/lots/SZ-BC2-B0.md`
- **Forbidden Paths** — `size-budget.json`, `.track/**`, `kernel/**`, `host/**`, `packages/**`, `test/**`, `tools/**`, `bench/**`, `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`
- **Conditional Paths** — All other tracked paths require a BR312-EXn entry with rationale, impact and rollback.

## Feedback Loop
No exceptions declared. Keep the incoming main budget in full during the merge.

## Plan / Todo
1. Verify the registry, fixtures, divergence ids, tool pins and linked bodies.
2. Recompute the ledger on main and compare release builds, size gates and parity tests.
