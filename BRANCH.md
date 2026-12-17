# Feature — L9c S3 split

## Objective
Implement split from L9c §5.3 and replay the five recorded S3 cases.

## Scope / Guardrails
- Work in tmp/plan-l3 with commits via make commit and the attribution hook.
- Clean-room Rust, zero dependencies, zero Python, English text.
- Preflight suffix capacity before writes. Bound work per poll and preserve limits.
- Review at +2700 gzip core bytes. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (branch-local)
  - `kernel/src/cmd/split.rs`
  - `kernel/tests/l9c-s3.rs`
  - `test/l9c-s3.test.mjs`
  - `test/parity/l9c-s3.test.mjs`
  - `test/registry/l9c-s3.json`
  - `test/cases/l9c-s3/**` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**
  - Every unlisted path, including other commands, shared infrastructure, specs,
    budgets, exclusions, Makefile, manifests, workflows, hooks and LICENSE.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
Report size, gates and divergences to the conductor in tmp/REPORT.md.

## Plan / Todo (lot-based)
- [ ] Measure the origin/main baseline and import the recorded pairs.
- [ ] Implement and register split with resumable VFS writes.
- [ ] Verify release tests, parity, build and size. Leave integration to the conductor.
