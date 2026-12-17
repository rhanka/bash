# Feature: L16a-1 S2 (A2) DEFLATE bit and block writer

## Objective
Implement the RFC 1951 low-bit writer, stored and fixed blocks, and match coding.
Verify the raw payload of every step in 11-lengths and 12-matches before gzip registration.

## Scope / Guardrails
- Work in tmp/plan-a2 and commit in its local lane clone via make commit with hooks enabled.
- English text, no attribution, no Python, no new dependencies or reference source access.
- Keep the unlinked core growth at zero bytes. Target 570 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/def_bits.rs`
  - `kernel/tests/l16a1-s2.rs`
  - `test/l16a1-s2.test.mjs`
  - `test/parity/l16a1-s2.test.mjs`
  - `test/registry/l16a1-s2.json`
  - `test/cases/l16a1-s2/**` (unchanged import from origin/spec/remaining only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/lots/**`
  - All other paths, including registry infrastructure and other slices.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BR16a-EXn with rationale, impact and rollback before any scope exception.

## Feedback Loop
- Report unresolved behavior, size changes and integration needs to the conductor.

## Plan / Todo (lot-based)
- [x] Lot 0 — Confirm A2 scope, branch and prerequisites.
- [ ] Lot 1 — Implement bounded, budgeted bit and block output.
- [ ] Lot 2 — Validate fixtures, release tests, paired sizes and bundle.
- [ ] Integration — Conductor removes BRANCH.md before merge. CI runs the full check.
