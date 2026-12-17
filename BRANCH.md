# Feature — L9c S3 split

## Objective
Implement split from L9c §5.3 and resolve PR #230 review findings B1–B4.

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
  - `test/cases/l9c-s3/**` (preserve the five pinned pairs and add oracle regressions)
- **Forbidden Paths (must not change in this branch)**
  - Every unlisted path, including other commands, shared infrastructure, specs,
    budgets, exclusions, Makefile, manifests, workflows, hooks and LICENSE.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
Report size, gates and divergences to the conductor in tmp/REPORT-fix.md.

## Plan / Todo (lot-based)
- [ ] Check option precedence, safe integer and suffix bounds against the oracle.
- [ ] Preflight the output limit in all modes before writing.
- [ ] Verify release tests, parity, build and size against the PR base.
