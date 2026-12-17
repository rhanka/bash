# Feature — L16a-1 S18 tar creation

## Objective
Walk VFS sources in order and produce a bounded, padded tar stream using A6 and A7.
Verify case 37 and both review rounds before A13 registers tar.

## Scope / Guardrails
- Worktree `tmp/plan-a18`, branch `feat/l16a1-s18`. Commit via make commit with the hook active.
- English only. Zero Python and zero dependencies. No shipped core growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_create.rs`
  - `kernel/tests/l16a1-s18.rs`
  - `test/l16a1-s18.test.mjs`
  - `test/parity/l16a1-s18.test.mjs`
  - `test/registry/l16a1-s18.json`
  - `test/cases/l16a1-s18/37-tar-source.case.json` (unchanged import)
  - `test/cases/l16a1-s18/37-tar-source.snap.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/lots/**`
  - Other slices, registration, generated bindings and all unlisted files
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Record BR18-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- No exceptions requested. Report integration needs to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm baseline and slice ownership.
- [x] Import case 37 unchanged and test native source creation.
- [x] Preserve source spellings and return completed archives with recoverable source errors.
- [x] Check each round-one finding with a native regression under single-unit fuel.
- [x] Report stat failures even for excluded sources. Prune excluded directories before descent.
- [x] Verify release suites, build, paired size and R4 counts. Leave full CI to integration.
