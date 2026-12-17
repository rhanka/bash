# Fix L15b-1 S2 (Y2) — review of YAML scalars and flow collections

## Objective
Resolve and check scalar map keys and fold multiline flow and quoted scalars.
Preserve the bounded Y2 cursor and its block reader interface.

## Scope / Guardrails
- Work in tmp/plan-y2 on feat/l15b1-s2. Use the local lane clone for commits.
- Use make commit with the hook enabled. English only. Zero Python.
- Bound work and memory, preserve terminal failures and keep core growth at zero.
- Split before 950, hard limit 1,000.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (branch only)
  - `kernel/src/cmd/parts/y_flow.rs`
  - `test/parity/l15b1-s2.test.mjs`
  - `test/cases/l15b1-s2/*.{case,snap}.json` (new review cases only)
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
- [ ] Measure the common PR base and probe the oracle.
- [ ] Correct B1 and B2 and cover review diagnostics with native oracle replay.
- [ ] Verify both kernel configurations, snapshot hashes, release build and size deltas.
- [ ] Remove this temporary file before integration and verify the lane bundle.
