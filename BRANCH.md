# Feature: L16a-1 S8 tar member extraction

## Objective
Stream selected tar members to stdout or through A17 under the extraction root.
Honor stripping, keep, verbose output, permissions and timestamp options.

## Scope / Guardrails
- Work on `feat/l16a1-s8` in `tmp/plan-a8` via its lane clone.
- Use `make commit` with the hook active, English text and no attribution.
- No Python or new dependencies. Stop at zero linked core growth.
- A13 owns registration and composite replay. Reuse A6, A7 and A17.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/tar_extract.rs`
  - `kernel/tests/l16a1-s8.rs`
  - `test/l16a1-s8.test.mjs`
  - `test/parity/l16a1-s8.test.mjs`
  - `test/registry/l16a1-s8.json`
  - `test/cases/l16a1-s8/**` (verbatim from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/lots/**`
  - All other rows, generated bindings, manifests, exclusions and judges.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Record BRxx-EXn in Feedback Loop with reason, impact and rollback before changes.

## Feedback Loop
- No scope exceptions.

## Plan / Todo (lot-based)
- [x] Baseline core size and rules, import pairs 24–26 unchanged.
- [x] Implement resumable extraction and native member tests.
- [x] Verify release tests in both configurations, parity fixtures and paired build.
- [x] Deliver the verified bundle for integration and scope file removal.

## PR 267 review follow-up
- Match verbose stderr for kept members, including stripped paths.
- Suppress directory names on stdout extraction while retaining empty file names.
- Exercise both changes with native frames and recheck the release and size gates.

## PR 267 round 2
- Keep the A8 boundaries above. Limit changes to this file and tar_extract.rs.
- Match verbose directory names for new and existing targets, including -k,
  redirection to -C, stripped names, dot components and repeated separators.
- Check the emitted byte count before mutation and cover both review findings
  with native tests. Compare temporary oracle probes with the native frame.
