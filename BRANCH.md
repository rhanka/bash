# Feature — L15b-2 S1 (X1) XML reader

## Objective
Decode XML into the shared yq value arena. Check the eleven recorded probes in
01-xml and 02-attributes before dispatcher linkage in X6.

## Scope / Guardrails
- Work in tmp/plan-x1 on feat/l15b2-s1 using the lane clone for make commit.
- English text, active attribution hook, no Python or new dependencies.
- Stop at any shipped growth. Split before 950 lines outside test/cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_xml.rs`
  - `kernel/tests/l15b2-s1.rs`
  - `test/l15b2-s1.test.mjs`
  - `test/parity/l15b2-s1.test.mjs`
  - `test/registry/l15b2-s1.json`
  - `test/cases/l15b2-s1/**` (unchanged oracle pairs from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All other paths including Y1, jq, registry infrastructure and X6.
- **Conditional Paths (allowed only with explicit exception)**:
  - None.
- **Exception process**:
  - Record BR15b-EXn with reason, impact and rollback before any scope change.

## Feedback Loop
Report blockers, deferred work and decisions to the conductor.

## Plan / Todo (lot-based)
- [ ] Verify baseline and recorded oracle hashes.
- [ ] Implement metered XML events, ordered objects, arrays and custom labels.
- [ ] Test limits, cancellation and declaration rejection.
- [ ] Run release tests, parity checks and paired WASM measurements.
- [ ] Conductor removes this scope file before integration.
