# Bench probes for SZ-BC2 B1

## Objective
Measure M3b forms F and W separately and M5 after the first execution.
Keep the probes informational until B2 connects them to CI.

## Scope / Guardrails
- Work on `feat/szbc2-b1` in `tmp/szbc2-b1` with commits in the local clone.
- Use Node built-ins, the public shell interface and existing bench helpers.
- Preserve default sampling, reports, thresholds and exit status.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `bench/**`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/**`
  - `test/**`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Pin the loop workloads and verify execution on every sample.
- [ ] Measure first-exec RSS against fresh empty ESM controls.
- [ ] Test invalid observations, zero work and ratio denominators.
- [ ] Run bench tests and compare release artefacts and R4 counts.
