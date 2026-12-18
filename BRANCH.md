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

The incoming PR also failed both executable help checks. The registry count
dropped when curl lacked its network grant. An explicit command filter now
controls the listing independently of capability checks.

The base size gate passes with R1 at 49, R4 at 3,593, R6 at 20 and R10 at 262.
The shipped core fell from 916,561 to 877,160 bytes with gzip level 9.
The local M1 median fell from 19.217 ms to 18.435 ms, or 0.160 times the
reference median. The hosted run remains to be confirmed.

## Plan / Todo (lot-based)
- [x] Lot 0 — Measure the original PR and identify oversized bodies and drop glue.
- [x] Lot 1 — Share cleanup paths and split large functions without changing behavior.
- [x] Lot 2 — Reduce cold startup and compare the M1 workload.
- [x] Lot 3 — Verify both kernel test configurations, release build, size rules and Node suites.
