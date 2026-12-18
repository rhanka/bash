# Spec — SZ-BC2 bytecode migration after command parity

## Objective
- [x] Write an executable, measured plan for shrinking the shell and command evaluators while retaining parity, speed and sandbox limits.

## Scope / Guardrails
- [x] Limit this branch to design in `tmp/sz-bytecode` and use its local clone for commits and release builds.
- [x] Use selective staging, `make commit`, the commit hook and at most 150 changed lines per commit.
- [x] Use English, zero Python, local tools and project sources only. Leave benchmark series to CI.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `spec/lots/SZ-BC2.md`
  - `tmp/**` for ignored measurements, clone, bundle and report only
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `.cursor/rules/**`
  - `kernel/**`, `host/**`, `packages/**`, `wit/**`, `test/**`, `bench/**`, `tools/**`
  - `size-budget.json`, `.track/**` and all remaining tracked files outside the allowed paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**
  - Other lot specifications under `spec/lots/**`
- **Exception process**
  - Declare any BR307-EXn in Feedback Loop before changing scope, with reason, impact and rollback. None used.

## Feedback Loop
- [x] Record the 18 December order of work. Complete command parity before production bytecode changes.
- [x] Record open evidence. The base registers 79 defaults. The local retention control cannot establish a CI verdict. The projection remains above target.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Check `spec/sz-bytecode`, base revision, template and boundaries. Verify the clone uses the shared targets.
- [x] **Lot 1 — Evidence**
  - [x] Build the release and named cores. Check the size gate measurements, module totals, spike evidence and raise history.
- [x] **Lot 2 — Execution contract**
  - [x] Specify the VM, resource limits, compatibility boundaries and falsifiable feasibility tests.
- [x] **Lot 3 — Migration and exit gates**
  - [x] Define differential cases, per-slice byte and speed gates and repayment of recorded raises.
  - [x] Order feasibility checks and the shell migration up to removal of the old interpreter.
  - [x] Plan evaluator trials, residual cuts and rollback.
- [x] **Lot 4 — Final validation**
  - [x] Recheck release and named builds, gzip, R4, document arithmetic, scope, attribution and commit sizes.
  - [x] Run the focused gate, parity, epoch, limit and slicing tests. Delivery evidence goes in `tmp/REPORT.md` with the verified bundle ref.
