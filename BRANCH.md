# Feature — L15b-2 S4 (X4) TOML document reader

## Objective
Bind TOML dotted keys, sections and arrays of tables in the jq arena using X3 values.
Preserve the recorded duplicate diagnostic and leave format activation to X6.

## Scope / Guardrails
- Work on feat/l15b2-s4 in tmp/plan-x4, committing in the lane clone via make commit.
- English text, no attribution trailers, zero Python or third-party dependencies.
- Budget 650 lines estimated, split before 950, 1000 maximum outside test/cases.
- No increase in shipped core gzip bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_toml.rs`
  - `kernel/tests/l15b2-s4.rs`
  - `test/l15b2-s4.test.mjs`
  - `test/parity/l15b2-s4.test.mjs`
  - `test/registry/l15b2-s4.json`
  - `test/cases/l15b2-s4/05-toml-tables.{case,snap}.json` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`
  - All other rows, shared modules, registry and build machinery.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BRxx-EXn in Feedback Loop with rationale, impact and rollback before any exception.

## Feedback Loop
- No scope exceptions requested.

## Plan / Todo (lot-based)
- [x] Measure the base and import the pinned case and snapshot.
- [x] Bind names, tables and table arrays with metered and resumable traversal.
- [x] Validate fixture bytes, limits, both kernel test modes and paired build sizes.

## Round 1 review
- [x] Match the multiline key diagnostic for both quote styles and verify the opening caret.
- [x] Recheck both release suites, shell fixtures and size limits against the PR base.
