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
- [x] Replay groups 64–67, 69c and 72 with ordered coverage.
- [x] Check grants, cancellation, resource balance and single-unit fuel (67, 68b).
- [x] Verify the registry, browser, M4 result, parity, kernel suites and size.
- [x] Review round 1 (B1): only `?` may follow an unparenthesized
      `cmd | getline [var]`; record cases 97–99 on the oracle.

## Validation

- Cases 64–67, 69c, 72 and 91 replayed all 22 steps with no S8 exclusions.
  Direct case 68b includes cancellation during a lazy read in a nested AWK child.
- Both AWK flags and all 34 statement and expression IDs matched in order at
  fuel 1. The browser removed only command flags.
- Release kernel suites passed 1,526 and 1,572 tests, one ignored each.
  Full parity passed 2,229 tests with 278 skips. All 120 direct L14a and size
  tests passed. The L12 sum was 4930326 and M4 measured 7.628 ms median,
  9.125 ms p95 in a single sampling window.
- Core gzip measured 891,104 bytes, down 4 from S7 and up 9,044 from main.
  R1 was 49, R4 was unchanged at 3,593, R6 was 20 and R10 was 264.
- A separate probe found that a new export in the calling script reaches the
  child under §4.3 while the reference sees only the seeded value in that probe.
  Keep the specified exported environment and flag the difference for review.
- Review round 1, after merging S7: a ternary after `cmd | getline [var]`
  selects on the getline result within its arm, and any other operator ends
  the expression. Else arms accept assignments, and the caret, star, slash and
  percent tokens use the reference names. Cases 97–99 add 187 oracle steps.
  Release kernel suites passed 1,527 and 1,573 tests. The full Node suite
  passed 3,684 tests with 0 failures. Core gzip is 893,807 bytes, up 31 from
  the merged base. R1 is 48, R4 is 3,593, R6 is 20 and R10 is 265.
