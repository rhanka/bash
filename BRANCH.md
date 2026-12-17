# Fix rg ancestor ignore discovery in L16d S3

## Objective
Resolve PR #260 round 2 B1 for working directory ancestors, explicit roots and nested walks.

## Scope / Guardrails
- Work in tmp/plan-r3 and commit in the lane clone via make commit with hooks.
- Preserve the R3 interface, metering, English text, zero Python and zero shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_walk.rs`
  - `test/parity/l16d-s3.test.mjs`
  - `test/cases/l16d-s3/17-ancestors.{case,snap}.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`, `.track/**`
  - All other implementation paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Existing oracle fixtures.
  - `kernel/src/cmd/parts/rg_ignore.rs`
- **Exception process**:
  - Declare the reason, impact and rollback under Feedback Loop before any exception.

## Feedback Loop
- BR260-EX2 covers R7 ignore matching for B1. The oracle matches intermediate
  components even for direct operands. Only the R7 cursor knows rule order and
  directory-only flags. Restrict the change to ignore rules and keep command
  globs unchanged. Revert the isolated matcher commit to roll it back.

## Plan / Todo (lot-based)
- [ ] Measure the PR base and probe ignore discovery with just-bash 3.6.0.
- [ ] Fix R3, record new oracle steps and replay them with one unit of fuel.
- [ ] Verify both release library suites, build, Node checks, size and attribution.
- [ ] Retire the scope before bundle handoff.
