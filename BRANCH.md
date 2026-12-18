# Feature for L15b-3 S1 (I1) — INI documents

## Objective
Read and write ordered INI documents in the shared yq arena. Keep activation in I4.

## Scope / Guardrails
- Work in `tmp/plan-i1` on `feat/l15b3-s1`. Use the local clone and hook via `make commit`.
- No third-party dependencies, Python, reference sources or attribution trailers.
- Stop at any shipped core growth. Split before 950 changed lines outside cases.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (temporary)
  - `kernel/src/cmd/parts/y_ini.rs`
  - `kernel/tests/l15b3-s1.rs`
  - `test/l15b3-s1.test.mjs`
  - `test/parity/l15b3-s1.test.mjs`
  - `test/registry/l15b3-s1.json`
  - `test/cases/l15b3-s1/{03-reader,04-headers}.{case,snap}.json`
  - `test/cases/l15b3-s1/{01-ini,02-ini-out}.{case,snap}.json` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other paths, including other adapters, registries, generated bindings and exclusions.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record BRxx-EXn with rationale, impact and rollback before a scope exception.

## Feedback Loop
- BR282-EX1 extends the I1 cases with 03–04 to replay review regressions. Only test data and I1 tests depend on the new files. Revert the added probes with their replay entries to roll back.
- Report ambiguities and measured size changes to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm Y1 interfaces, baseline revision and scope.
- [x] Implement INI input and output with metered, resumable scans.
- [x] Replay 01 and 02 natively and validate recorded hashes.
- [x] Check both kernel test configurations, paired release builds and size rules.
- [x] Resolve all eight I1 review findings and run the paired checks again.
- [ ] Check empty INI section paths and separators against the oracle in both polling modes.
- [ ] Verify literal bracket keys and array suffixes alongside empty section names.
- [ ] Hand off the bundle for integration and removal of this scope file before merge.
