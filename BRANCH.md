# feat: Confine tar extraction targets

## Objective
Implement the L16a-1 S17 destination and write policy for tar extraction.

## Scope / Guardrails
- Work in tmp/plan-a17 on feat/l16a1-s17 with a local commit clone and shared release target.
- Use make commit with the attribution hook. English only. No Python.
- Stop at zero shipped growth. A8 applies the plan and A13 registers tar.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_target.rs`
  - `kernel/tests/l16a1-s17.rs`
  - `test/l16a1-s17.test.mjs`
  - `test/parity/l16a1-s17.test.mjs`
  - `test/registry/l16a1-s17.json`
  - `test/cases/l16a1-s17/36-parents.case.json` (verbatim)
  - `test/cases/l16a1-s17/36-parents.snap.json` (verbatim)
- **Forbidden Paths (must not change in this branch)**:
  - All other files including Makefile, package.json, LICENSE, .github/workflows/**, .githooks/**,
    docker-compose*.yml, Dockerfile*, size-budget.json, spec/lots/** and other slices.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BR17-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report missing atomic confinement for mounts to the conductor for L7b.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure origin/main and import 36-parents.
- [ ] Lot 1 — Validate member components and enforce the VFS write policy.
- [ ] Lot 2 — Test native containment and case 36, compare release builds and verify the bundle.
