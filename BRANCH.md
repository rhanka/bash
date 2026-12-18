# SZ-BC2 B2 speed gate

## Scope / Guardrails
Judge the eleven required Node rows and record the B3 baseline proposal. Use
Node built-ins and preserve the product and reference pins.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `bench/**`, `.github/actions/bench/action.yml`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`, `host/**`, `Makefile`, `package.json`, `size-budget.json`, `.track/**`
- **Conditional Paths (allowed only with explicit exception)**:
  - `.github/workflows/**`, `tools/**`, `test/**`

## Feedback Loop
- **BR2-EX1** permits `.github/workflows/bench.yml` to opt into baseline recording.
  Impact is limited to manual dispatch. Revert the workflow change to roll back.
- **BR2-EX2** permits the B2 suite and the shared M4 fixture in the L14a test.
  Impact is bench coverage and test fixture reuse. Revert those tests to roll back.
- **BR2-EX3** permits SZ-0b tests for base staging and CI wiring.
  Impact is bench validation. Restore the prior assertions to roll back.
