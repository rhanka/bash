# fix: Count dot components in tar extraction

## Objective
Resolve B1 in PR #245 for L16a-1 A17. Match just-bash 3.6.0 component
counting without relaxing containment or changing archive selection.

## Scope / Guardrails
- Work in tmp/plan-a17, commit on feat/l16a1-s17 in the local clone.
- Use make commit with the attribution hook. English only. No Python.
- Share the release target. The shipped core must not grow.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/tar_target.rs` (implementation and native tests)
- **Forbidden Paths (must not change in this branch)**:
  - All other tracked files including Makefile, package.json, LICENSE,
    .github/workflows/**, .githooks/**, .track/**, size-budget.json,
    oracle pairs and exclusions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BR17-EXn in Feedback Loop with rationale, impact and rollback.

## Feedback Loop
- Report resume integrity and limit mapping notes to the conductor for L7b, A8 and A13.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure the PR base and reproduce B1 with temporary oracle probes.
- [ ] Lot 1 — Check dot, empty and parent components and the extracted file paths.
- [ ] Lot 2 — Verify both release library suites, build, Node checks, size and bundle.
