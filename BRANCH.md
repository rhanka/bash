# feat: L16b S2 (N2) checked connection addresses

## Objective
Resolve one permitted HTTP(S) destination per hop. Validate every address and
return a frozen address and family for the Node transport.

## Scope / Guardrails
- Work in `tmp/plan-n2` on `feat/l16b-s2`, with commits via `make commit` in the local clone.
- English only, zero Python, no attribution trailers, no new dependencies.
- No real network traffic. Use injected lookups and the pinned case 03.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/node/net-address.js`
  - `test/l16b-s2.test.mjs`
  - `test/parity/l16b-s2.test.mjs`
  - `test/cases/l16b-s2/03-resolution.case.json` (verbatim import)
  - `test/cases/l16b-s2/03-resolution.snap.json` (verbatim import)
  - `kernel/tests/l16b-s2.rs`
  - `test/registry/l16b-s2.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`, `kernel/src/**`
  - All other slices, registry infrastructure, generated files and parity exclusions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - All paths outside this scope require a documented exception.
- **Exception process**:
  - Record BR16b-EXn with reason, impact and rollback in Feedback Loop before any exception.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [ ] Verify the origin/main baseline and case 03 hash.
- [ ] Check literals, all lookup answers, private ranges, failures and pinning.
- [ ] Run direct host tests, release library suites and paired size checks.
- [ ] Leave HTTP exchange to N3 and full shell replay to N9. Remove this scope file before integration.
