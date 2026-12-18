# Fix — L16a-1 A13 tar integration review

## Objective
Resolve the five blocking findings on PR #288 after merging the S9 fixes.

## Scope / Guardrails
- Work on feat/l16a1-s13 in tmp/plan-a13/tmp/lane-clone.
- English commits with the repository hook. No attribution trailers.
- Use only shell and Node tooling and the black-box oracle.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`, `kernel/src/cmd/tar.rs`
  - `test/l16a1-s13.test.mjs`, `test/parity/l16a1-s13.test.mjs`
  - `test/cases/l16a1-s13/*`
- **Forbidden Paths (must not change in this branch)**
  - All other paths including Makefile, package.json, LICENSE, .githooks/**,
    .github/workflows/**, .track/** and size-budget.json.
- **Conditional Paths (allowed only with explicit exception)**
  - The tar parts and parity records named below.
- **Exception process**
  - Record rationale, impact and rollback in the feedback loop.

## Feedback Loop
- BR13-EX1 — The owner requests all review fixes across the integrated parts.
  Extend scope to kernel/src/cmd/parts/tar_{args,change,create,list,extract,target}.rs
  for operation-specific errors, timestamp selection and path handling.
  Keep the confined write checks. Revert the corresponding fix to roll back.
- BR13-EX2 — Section 4.3 permits different Huffman groups. Record case 40 in
  DIVERGENCES.md and test/parity/exclusions.json, consumed by
  test/parity/l16a1-s11.test.mjs. Retain semantic checks in S13.
  Remove the exception when the encodings match.
- BR13-EX3 — If needed, pin source timestamps in test/cases/l16a1-s9/27-append.*
  for deterministic update order. Re-record against the oracle and preserve
  every expected output. Restore the fixture pair to roll back.

- BR13-EX4 — The integrated named build measures R6 23 and R10 300.
  Outline hot stages in kernel/src/cmd/parts/{bz_*,bwt,deflate*}.rs as well as
  tar parts and consolidate container cleanup in kernel/src/mem/vec.rs.
  The impact is generated code size across the kernel. Preserve allocation
  and release semantics and rerun both kernel suites. Revert these size
  commits to restore the original code generation.

## Plan / Todo (lot-based)
- [x] Measure the updated S9 base and review the integration boundaries.
- [x] Merge S9 and add regressions for the five A13 findings.
- [x] Run both release suites, build, replay tar cases and verify size gates.

## Validation
Both release suites, codec and memory tests, the package build and Node tests
passed. V106 is the sole parity exclusion. R4 is unchanged at 3,593. R6 is 21
and R10 is 248. The gzip core is 754,494 bytes, up 48,847 from S9 and 2,698
from the incoming S13 tip. The increase exceeds the A13 estimate and needs
conductor review. No budget changes are included.
