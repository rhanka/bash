# Fix L16d R2 named rg replacements

## Objective
Resolve PR 236 round two by expanding named captures across replacement polls.

## Scope / Guardrails
- Work in tmp/plan-r2 and its local clone. Use make commit with the hook.
- English only, zero Python, no attribution and no new dependencies.
- Keep the PR within 1000 lines outside test/cases and zero shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/rg_match.rs`
  - `test/parity/l16d-s2.test.mjs`
  - `test/cases/l16d-s2/15-names.*.json`
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `size-budget.json`, `.track/**`, `spec/**`, prior recordings and all other paths.
- **Conditional Paths (allowed only with explicit exception)**
  - `kernel/src/regex/**`
- **Exception process** Record a BR16d-EXn reason, impact and rollback here before edits.

## Feedback Loop
- Reuse the existing L8a group index. Leave command registration to R5.

## Plan / Todo (lot-based)
- [x] Confirm branch base, review findings and oracle behavior.
- [ ] Fix named references and test chunk boundaries and multiple patterns.
- [ ] Verify both release library configurations, build, Node tests and size.
- [ ] Retire temporary scope and verify the branch bundle.
