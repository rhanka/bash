# feat: Parse tar options and select members

## Objective
Implement L16a-1 S7 (A7) for A18, A20 and A13. Preserve the pinned
just-bash 3.6.0 results for grammar, selection and flag handling.

## Scope / Guardrails
- Work in tmp/plan-a7 via the local lane clone. Use make commit with hooks.
- English text, zero Python, no new dependency, no shipped core growth.
- Native tests until A13 registers tar. Leave archive and VFS I/O to their owners.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_args.rs`
  - `kernel/tests/l16a1-s7.rs`
  - `test/l16a1-s7.test.mjs`
  - `test/parity/l16a1-s7.test.mjs`
  - `test/registry/l16a1-s7.json`
  - `test/cases/l16a1-s7/**` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including other slices, spec/lots/**, size-budget.json,
    Makefile, package.json, LICENSE, .githooks/**, .github/workflows/**,
    docker-compose*.yml and Dockerfile*.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report ambiguities to the conductor. No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Measure origin/main and validate cases 22, 23 and 90-tar-flags.
- [ ] Implement bounded parsing and member selection.
- [ ] Verify release suites, paired sizes, attribution and bundle.
