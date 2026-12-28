# Build: Isolate pilot CI and move smoke

## Objective

Move the pinned Binaryen splitter smoke to a dedicated, manually dispatched CI workflow.

## Scope / Guardrails

- Branch `build/lazy-ci-workflow` in `tmp/lazy-lot2-ci`, based on `origin/main` at `a05987748d`.
- Apache-2.0. English source and documentation. Zero Python and zero runtime dependencies.
- Required shipped-artifact delta is `0/0/0` (total gzip, total Brotli, cold gzip).

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `.github/workflows/lazy.yml`
  - `tools/lazy/ci.mjs`
  - `tools/lazy/smoke.mjs`
  - `test/fetch-tools.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - Every tracked path outside the allowlist, including `kernel/**`, `host/**`, `.github/actions/**` and all other workflows.
  - `tools/build.mjs`, `tools/lib.mjs`, `tools/fetch-tools.mjs`, `tools/pins.json`, `tools/components.json`, `tools/size-gate.mjs` and `size-budget.json`.
  - `package.json`, `.track/**`, `Makefile`, `LICENSE`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*` and `harness.profile.json`.
- **Conditional Paths (require an explicit exception)**:
  - `.github/workflows/lazy.yml` under the workflow protection in `harness.profile.json`.
- **Exception process**:
  - Declare the ID, reason, impact and rollback in the Feedback Loop before editing a protected path.

## Feedback Loop

- **BR02-EX1** — .github/workflows/lazy.yml: Permit a dedicated manual job to acquire and test the pinned splitter. The job runs on demand with an isolated cache, so routine PR checks incur zero pilot jobs. Rollback is to remove `.github/workflows/lazy.yml`.

## Plan / Todo (lot-based)

- **Lot 0 — Baseline & constraints**. Confirm the worktree, base and exception.
- **Lot 2 — Pilot CI and smoke**. Add the manual workflow and runners, then remove the download case from the fixture suite.
- **Final validation**. Check JS and workflow syntax, run the network-free fixtures, and verify the diff and branch scope.
