# Fix L16d S2 rg matching and replacement

## Objective
Resolve the four R2 review findings on feat/l16d-s2. Keep command integration in R5.

## Scope / Guardrails
- Work in tmp/plan-r2 and its local clone. Use make commit with the hook.
- Use English, zero Python, no attribution and no new dependencies.
- Maintain zero shipped growth and at most 1000 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/rg_match.rs`
  - `test/parity/l16d-s2.test.mjs`
  - `test/cases/l16d-s2/**` (new review probes only)
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `size-budget.json`, `.track/**`, `spec/**`, pinned cases and all other paths.
- **Conditional Paths (allowed only with explicit exception)**
  - `kernel/src/regex/{engine,mod,parser}.rs`
- **Exception process** Record reason, impact and rollback here before edits.

## Feedback Loop
- BR16d-EX1. Only the L8a engine can resume ordered captures and preserve
  competing threads. Expose a bounded internal capture call in engine.rs and
  mod.rs. Keep existing callers unchanged. Revert with the R2 scan change.
- BR16d-EX2. Reuse L8a boundary assertions and postfix parsing for rg without
  duplicating the grammar. Limit any mod.rs and parser.rs changes to opt-in
  behavior. Revert with the R2 boundary and syntax changes.

## Plan / Todo (lot-based)
- [x] Confirm branch base and review findings.
- [ ] Fix matching, word boundaries, quantifiers and templates with regressions.
- [ ] Verify both library configurations, build, Node tests and size deltas.
- [ ] Retire temporary scope before integration and verify the bundle.
