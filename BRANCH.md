# Feature: L16d S2 — rg matching and captures

## Objective
Implement R2 on feat/l16d-s2. Supply bounded L8a matching, indexed byte spans,
captures and replacement for the future rg command. Leave registration to R5.

## Scope / Guardrails
- Work in tmp/plan-r2 and its local lane clone. Use make commit with the hook.
- English text, no attribution, zero Python, no new dependencies or host access.
- Stop at zero shipped growth. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/rg_match.rs`
  - `kernel/tests/l16d-s2.rs`
  - `test/l16d-s2.test.mjs`
  - `test/parity/l16d-s2.test.mjs`
  - `test/registry/l16d-s2.json`
  - `test/cases/l16d-s2/**` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other paths, including other slices, registry infrastructure and exclusions.
- **Conditional Paths (allowed only with explicit exception)**: none.
- **Exception process**: record BR16d-EXn with rationale, impact and rollback before changes.

## Feedback Loop
Report oracle ambiguities, scope or size stops to the conductor.

## Plan / Todo (lot-based)
- [x] Check base and ownership against the remaining plan and L16d.
- [ ] Import pinned 03 and 04 and test native transformations.
- [ ] Verify release tests, paired builds, size rules and bundle.
