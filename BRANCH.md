# Fix L16d S3 review findings for rg

## Objective
Match just-bash 3.6.0 on global ordering, explicit links, ignore conflicts and flag order.

## Scope / Guardrails
- Work in tmp/plan-r3 on feat/l16d-s3 using the local lane clone and make commit.
- Keep R3 resumable and metered. Preserve the R5 interface and zero core growth.
- English text, zero Python, no dependencies. Keep the attribution hook enabled.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_walk.rs`
  - `test/parity/l16d-s3.test.mjs`
  - `test/cases/l16d-s3/16-review.{case,snap}.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, `spec/**`, `.track/**`
  - All other paths outside the declared scope and exceptions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/parts/rg_args.rs`
- **Exception process**:
  - Declare reason, impact and rollback in Feedback Loop before editing.

## Feedback Loop
- BR260-EX1 covers review B4 under the instruction to fix all blockers. R1 folds
  unrestricted flags before R3 sees them. Change only that folding and its tests.
  Revert the isolated R1 commit to restore the previous behavior.

## Plan / Todo (lot-based)
- [ ] Record black-box cases and compare with the native probe.
- [ ] Fix B1 through B4 and test host resumption.
- [ ] Verify both release library suites, Node checks, size, scope and bundle.
- [ ] Retire this temporary scope before handoff.
