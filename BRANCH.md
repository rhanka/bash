# Feature: TOML value reader for yq

## Objective
Resolve the round-one review of L15b-2 S3 (X3). Decode TOML values into the
jq arena and return its end offset for X4.

## Scope / Guardrails
- Work in the local clone under tmp/plan-x3, branch feat/l15b2-s3.
- Use make commit with the attribution hook. English only. Zero Python.
- Keep the shipped core unchanged. Leave document binding to X4 and activation to X6.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_toml_value.rs`
  - `kernel/tests/l15b2-s3.rs`
  - `test/l15b2-s3.test.mjs`
  - `test/parity/l15b2-s3.test.mjs`
  - `test/registry/l15b2-s3.json`
  - `test/cases/l15b2-s3/04-toml-values.{case,snap}.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, all other rows and paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`, `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
No exceptions requested. Escalate scope and size decisions to the conductor.

## Plan / Todo (lot-based)
- [ ] Cover date and time forms, integer bounds, inline layout and redefinitions.
- [ ] Check diagnostics and resumability with native regression tests.
- [ ] Run release native and parity checks, compare size and report to the conductor.
