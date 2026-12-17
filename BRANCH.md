# Feature L15b-1 S2 — YAML scalars and flow collections

## Objective
Parse one YAML token or flow value into the shared jq arena and return its
ending byte offset for the block reader. Cover recorded cases 03 and 04.

## Scope / Guardrails
- Work in tmp/plan-y2 on feat/l15b1-s2. Use the local lane clone for commits.
- Use make commit with the hook enabled. English only. Zero Python.
- Bound work and memory, preserve terminal failures and keep core growth at zero.
- Target 790 changed lines outside fixtures. Split before 950, hard limit 1,000.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (branch only)
  - `kernel/src/cmd/parts/y_flow.rs`
  - `kernel/tests/l15b1-s2.rs`
  - `test/l15b1-s2.test.mjs`
  - `test/parity/l15b1-s2.test.mjs`
  - `test/registry/l15b1-s2.json`
  - `test/cases/l15b1-s2/{03-scalars,04-flow}.{case,snap}.json` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including sibling slices, build and registry sources,
    `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `size-budget.json`, exclusions, bindings and lot specs.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Declare BRxx-EXn under Feedback Loop with rationale, impact and rollback before any exception.

## Feedback Loop
No exceptions requested. Report ambiguities to the conductor.

## Plan / Todo (lot-based)
- [ ] Confirm Y1 contract, base build and size rules.
- [ ] Implement bounded scalar and flow parsing. Exercise both recorded groups natively.
- [ ] Verify both kernel configurations, snapshot hashes, release build and size deltas.
- [ ] Remove this temporary file before integration and verify the lane bundle.
