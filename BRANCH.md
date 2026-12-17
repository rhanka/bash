# Feature: L15b-2 S5 (X5) TOML writer

## Objective
Render ordered yq documents as TOML using the shared query arena and limits.
Exercise case 06 at the codec boundary. X6 owns command linkage and replay.

## Scope / Guardrails
- Work in tmp/plan-x5 on feat/l15b2-s5 with the local lane clone.
- Use make commit with the hook active. English only, no attribution trailers.
- No Python, dependencies or registry changes. Zero shipped core growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_toml_out.rs`
  - `kernel/tests/l15b2-s5.rs`
  - `test/l15b2-s5.test.mjs`
  - `test/parity/l15b2-s5.test.mjs`
  - `test/registry/l15b2-s5.json`
  - `test/cases/l15b2-s5/**` (unchanged import only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - Other slices, shared interfaces, judges and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BRxx-EXn with rationale, impact and rollback before changing scope.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [ ] Import 06-toml-out and measure origin/main.
- [ ] Write scalar rows, sections and arrays of tables with bounded traversal.
- [ ] Check native tests, oracle bytes, release build and size deltas.
- [ ] Deliver the bundle for integration and scope file removal by the conductor.
