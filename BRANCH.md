# Fix — L15b-1 S4 (Y4) YAML rendering, PR 273

## Objective
Resolve the eight renderer findings with byte-level regressions against just-bash 3.6.0.

## Scope / Guardrails
- Work in tmp/plan-y4 on feat/l15b1-s4. Use make commit with the repository hook.
- English text, zero Python, no new dependencies, no shipped growth before Y7.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/y_emit.rs`
  - `test/cases/l15b1-s4/**`, `test/parity/l15b1-s4.test.mjs`
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `.track/**`, `spec/**`, shared jq code, exclusions and other rows
- **Conditional Paths (allowed only with explicit exception)**
  - All remaining paths
- **Exception process**
  - Record BRxx-EXn with reason, impact and rollback before changing scope.

## Feedback Loop
- Report oracle ambiguities and integration work to the conductor.

## Plan / Todo (lot-based)
- [ ] Measure the PR base and check the eight findings against the oracle.
- [ ] Fix collection layout, literal padding, scalar style and escapes with regressions.
- [ ] Verify both release suites, build, parity, size and attribution. Remove temporary scope.
