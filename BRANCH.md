# Fix — L16b S8 (N8) curl response output review

## Objective
Correct failure dumps, VFS destinations, verbose output and write-out escapes.
Exercise the finish frame offline against pinned cases 12 and 15.

## Scope / Guardrails
- Work in tmp/plan-n8 via the owner-designated lane clone.
- Use make commit with the attribution hook. English text and zero Python.
- Fixture-only oracle probes. No registration or shipped core growth. Split before 950 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/curl_out.rs`
  - `kernel/tests/l16b-s8.rs`
  - `test/l16b-s8.test.mjs`
  - `test/parity/l16b-s8.test.mjs`
  - `test/registry/l16b-s8.json` (reserved, no registration)
  - `test/cases/l16b-s8/**` (unchanged import only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - Other rows, generated bindings, manifests, exclusions and all paths outside scope.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Log BR16b-EXn with reason, impact and rollback before a scope exception.

## Feedback Loop
- Escalate snapshot ambiguities or size growth to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and probe combined options against the pinned oracle.
- [ ] Correct all seven findings and add native regressions.
- [ ] Run release library suites, native output tests and snapshot validation.
- [ ] Compare paired builds, check attribution, report and bundle for integration.
