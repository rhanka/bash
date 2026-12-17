# Feature — L16a-1 S19 gzip file output

## Objective
Derive a single gzip destination, handle overwrite policy and remove the
source only after successful output. Leave command registration to S5.
Round 1 covers quiet overwrite refusals and resuming after a suffix rejection.

## Scope / Guardrails
- Work in tmp/plan-a19 on feat/l16a1-s19 and commit via make commit with hooks.
- Use charged kernel storage, resumable VFS access and the S4 options.
- Zero Python, English text, no attribution. Stop at any core gzip growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/gz_io.rs`
  - `kernel/tests/l16a1-s19.rs`
  - `test/l16a1-s19.test.mjs`
  - `test/parity/l16a1-s19.test.mjs`
  - `test/registry/l16a1-s19.json`
  - `test/cases/l16a1-s19/38-files.{case,snap}.json` unchanged from the spec branch
- **Forbidden Paths**
  - All other paths including other slices, spec, registry code, generated
    files, size-budget.json, exclusions, Makefile, package.json, LICENSE,
    .github/workflows/**, .githooks/**, Dockerfile* and docker-compose*.yml.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record BR19-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- Report blockers and deferred work to the conductor.

## Plan / Todo (lot-based)
- [x] Measure the main build and import the pinned case.
- [x] Test S19 file policy, suspension and failure handling.
- [ ] Check quiet diagnostics against the oracle and add native regression tests.
- [ ] Run release tests with both feature settings and verify the size delta.
- [ ] Hand off the bundle for integration and scope file removal.
