# Feature: L16b S3 single HTTP exchange

## Objective
Implement N3 for one authorized HTTP(S) hop to an N2 endpoint. Preserve the
origin, enforce the deadline and byte cap, and leave redirects to N4.

## Scope / Guardrails
- Work in tmp/plan-n3 on feat/l16b-s3. Commit in the local lane clone via make commit.
- Use Node built-ins only. Keep this module outside shipped entry points until N9.
- No attribution trailers. English text only. No Python.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/node/net-request.js`
  - `test/l16b-s3.test.mjs`
  - `test/parity/l16b-s3.test.mjs`
  - `kernel/tests/l16b-s3.rs`
  - `test/registry/l16b-s3.json`
  - `test/cases/l16b-s3/**` (unchanged copies from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - Other slices, the fixture, generated files, exclusions and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- No exceptions requested. Report integration needs to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm scope, N2 contract and base revision.
- [ ] Pin the endpoint and bound a single exchange.
- [ ] Check transport and size observations in 04 and 05, including the snapshot hashes.
- [ ] Run release library tests, build, compare against zero core growth and verify the bundle.
