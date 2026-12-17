# Feature: L16b S7 fetch suspension (N7)

## Objective
Carry bounded fetch metadata, staged uploads and response bodies through the existing WIT
contract. Require a network grant and an injected handler. Leave curl registration to S9.

## Scope / Guardrails
- Branch `feat/l16b-s7` in `tmp/plan-n7`. Use the lane clone and make commit with hooks.
- English text, no attribution, no Python, no new dependencies or external requests.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/glue/adapt.rs`
  - `host/core/driver.js`
  - `host/core/serve-fetch.js`
  - `test/l16b-s7.test.mjs`
  - `test/parity/l16b-s7.test.mjs`
  - `kernel/tests/l16b-s7.rs`
  - `test/registry/l16b-s7.json`
  - `test/cases/l16b-s7/11-wire.case.json` (unchanged from origin/spec/remaining)
  - `test/cases/l16b-s7/11-wire.snap.json` (same)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, WIT, generated bindings, budgets, specs and all other paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback in Feedback Loop before any exception.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and import case 11.
- [ ] Implement and test granted fetch suspension and cancellation.
- [ ] Verify release builds, parity evidence, size and commit limits before delivery.
