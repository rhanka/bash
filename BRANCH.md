# Feat: L14a S8 — sandboxed AWK pipe input and final coverage

## Objective
Complete the pipe getline contract and observable behavior in spec/lots/L14a.md
§§4.3, 5.7–5.9 and 7. Exercise the L12 M4 workload against the shipping engine.

## Scope / Guardrails
- Work in tmp/l14a-s8 with commits in tmp/lane-clone on feat/l14a-s8.
- Keep S7's nested dispatch, stdin leases and shared budgets. No host execution.
- Keep changes within 1,000 handwritten lines and 1,450 bytes of core gzip growth.
- Use release builds, local fixtures and the black-box recorder. English text only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `test/cases/l14a-s8/**`
  - `test/parity/l14a-s8.test.mjs`
  - `test/l14a-s8*.test.mjs`
  - `test/l14a-s4.test.mjs` for the existing L12 fixture and M4 correctness check.
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `.track/**`
  - `size-budget.json`
  - `tools/**`
  - `host/**`
  - `bench/**`
  - `wit/**`
- **Conditional Paths (allowed only with explicit exception)**:
  - `kernel/src/fiber/**` for scoped child dispatch and unwind checks.
  - `kernel/src/cmd/mod.rs` for the existing capture interface.
- **Exception process**: Record a BR14a-EXn reason, impact and rollback below before edits.

## Feedback Loop
- S7 already implements isolated child dispatch, scalar and record reads, exact
  cache keys, shared limits and close without rewind. Check the remaining forms
  and event order against the oracle before changing those paths.

## Plan / Todo (lot-based)
- [x] Check the S7 base, branch boundaries and existing cases.
- [ ] Replay groups 64–67, 69c and 72 with ordered coverage.
- [ ] Check grants, cancellation, resource balance and single-unit fuel (67, 68b).
- [ ] Verify the registry, browser, M4 result, parity, kernel suites and size.
