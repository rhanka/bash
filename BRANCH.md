# Feature: L16b S4 checked network redirects

## Objective
Implement N4 on top of N1–N3. Enforce policy, transformations and shared
request limits at each hop and return the final response with redirect metadata.

## Scope / Guardrails
- Work in tmp/plan-n4 on feat/l16b-s4. Commit in the local clone via make commit.
- Use only Node built-ins. Keep the adapter out of shipped entries until N9.
- English text, no attribution trailers, no Python. Stop at zero core growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/node/network.js`
  - `test/l16b-s4.test.mjs`
  - `test/parity/l16b-s4.test.mjs`
  - `kernel/tests/l16b-s4.rs`
  - `test/registry/l16b-s4.json`
  - `test/cases/l16b-s4/**` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - Other slices, fixture, generated files, exclusions and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- No exceptions requested. Report integration requirements to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm N4 scope, prerequisites and WIT response shape.
- [ ] Validate each redirect, apply scoped overrides and bound the whole request.
- [ ] Compare 06 and 07 against pinned snapshots and exercise direct failure cases.
- [ ] Verify release tests, build, paired sizes and bundle.
