# Feature — L6b-3 S3 stateful command visibility

## Objective
Expose alias, unalias and history through the standard registry. Route enabled
names to the existing fiber actions and respect per-shell command selection.
Handle --help before any alias or history mutation on all five dispatch forms.

## Scope / Guardrails
- Work in tmp/plan-b3 on feat/l6b3-s3, using the local lane clone for commits.
- Use make commit and the attribution hook. English only. Zero Python.
- Keep V43–45 and V74–76. Stop at +1,250 gzip core bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/stateful.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/alias.rs`
  - `kernel/src/fiber/history.rs`
  - `kernel/tests/l6b3-s3.rs`
  - `test/l6b3-s3.test.mjs`
  - `test/parity/l6b3-s3.test.mjs`
  - `test/registry/l6b3-s3.json`
  - `test/cases/l6b3-s3/*` (original pairs unchanged, plus B3 review regressions)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other paths, including shared assertions, exclusions and budget judges.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Record BRxx-EXn with rationale, impact and rollback before requesting a scope change.

## Feedback Loop
- BR03-EX1. The owner requested recorded option and help regressions for PR #234.
  Add only B3 cases and their snapshots. Revert the new pairs and their replay
  entries together to roll back.
- B2 owns the final help step of 07 after B3 integrates.

## Plan / Todo (lot-based)
- [ ] Confirm B1 and measure origin/main.
- [ ] Register the three names and gate POST dispatch. Keep unalias -a once.
- [ ] Replay 06, the first six steps of 07 and both flag cases.
- [ ] Verify release kernel tests, registry, shell isolation and size deltas.
- [ ] Verify help precedence, state preservation, flag hits and output limits.
- [ ] Leave full checks to CI and remove this scope file before integration.
