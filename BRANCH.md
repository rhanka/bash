# Required speed checks for SZ-BC2 B2

## Objective
Run both M3b forms, all four M4 commands and M5 beside the existing Node metrics.
Record the same-runner measurements for owner review and freezing in B3.

## Scope / Guardrails
- Stack `feat/szbc2-b2` on `feat/szbc2-b1` in `tmp/szbc2-b2`.
- Commit in the local clone. Use Node built-ins. Keep product and reference pins unchanged.
- Preserve base judges, browser reporting, construct ratios and linearity checks.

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
- **BR2-EX1** permits `.github/workflows/bench.yml` to publish B2 measurements in
  the bench job. Revert the workflow change to restore the previous job.
- **BR2-EX2** permits `test/szbc2-b2-bench.test.mjs` for standard test discovery
  and `test/l14a-s4.test.mjs` to share its log fixture with M4. Revert the test
  changes and restore the local fixture to roll back.
- **BR2-EX3** permits `test/sz-0b-bench.test.mjs` to check mandatory base staging
  and the injectable child runner. Restore the previous assertions if the
  nullable bootstrap path and original runner return.

## Plan / Todo (lot-based)
- [x] Check the L12 oracles before timing M4.
- [x] Require complete observations from the selected engines and record baselines.
- [x] Exercise failures, retries and the existing bench suites. Compare release bytes and R4.

## CI evidence
On this judge change the bench job uploads the B2 table in
`bench-self/results.json` within the `sz-0b-baseline` artifact. On later
product changes read `bench-results/results.json` from the base judges.
Check the run and commit ids, engine hashes, per-row verdicts and RSS controls.
A void attempt supplies no baseline. For B3 review the first valid
`baseline.recorded` and `baseline.breachCeilings` for inclusion in
`RECORDED` and `OPEN_BREACH_CEILING`. A green recording job with pending
records or open breaches leaves `decision.releaseReady` false.
