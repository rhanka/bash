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
- **BR314-EX1** permits only `test/szbc2-b1-bench.test.mjs` under `test/**`.
  The standard runner discovers tests under `test/`, so it misses `bench/b1.test.mjs`.
  Importing that suite adds its 11 checks to `make test` without running a benchmark series.
  To roll back, remove the entry file and run the suite directly with `node --test bench/b1.test.mjs`.

## Plan / Todo (lot-based)
- [x] Pin the loop workloads and verify execution on every sample.
- [x] Measure first-exec RSS against fresh empty ESM controls.
- [x] Test invalid observations, zero work and ratio denominators.
- [x] Run bench tests and compare release artefacts and R4 counts.
