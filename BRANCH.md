# Fix PR 309 size rules and cold startup

## Objective
Keep the integrated curl, tar, jq and yq behavior while bringing the named core
under the existing R6 and R10 ceilings and reducing cold shell startup time.

## Scope / Guardrails
- Work in the local clone under `tmp/fix-309` on `integ/parity-82`.
- Use the shared release targets, one compilation at a time.
- Preserve the shell API, capability checks and recorded command behavior.
- Stage files selectively and use the commit hook. Keep commits within 150 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/**` for code size, cleanup and startup
  - `host/core/**`, `host/node/**`, `host/index.js` for cold startup
  - `test/*.test.mjs`, `test/parity/fix-309.test.mjs`, `test/cases/fix-309/**`
- **Forbidden Paths (must not change in this branch)**
  - `size-budget.json`, `.track/**`, `bench/**`, `tools/size-gate.mjs`
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `docker-compose*.yml`, `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception)**
  - `tools/bundle.mjs` if the Node entry requires a packaging change
- **Exception process**
  - Declare BR309-EXn in the feedback loop with reason, impact and rollback before expanding scope.

## Feedback Loop
No exceptions declared.

## Plan / Todo (lot-based)
- [ ] Lot 0 — Measure the original PR and identify oversized bodies and drop glue.
- [ ] Lot 1 — Share cleanup paths and split large functions without changing behavior.
- [ ] Lot 2 — Reduce cold startup and compare the M1 workload.
- [ ] Lot 3 — Verify both kernel test configurations, release build, size rules and Node suites.
