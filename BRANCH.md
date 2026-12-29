# Build: Run the full bc2 library suite in the opt-in probe

## Objective

Run the full bc2 library test suite with a 12-minute timeout. Require a successful suite summary and passing results for both alias coverage regression tests.

## Scope and guardrails

- Branch `build/bc2-probe-full-suite`, based on `origin/main` at `963ba66628`, in worktree `tmp/fix-bc2-probe-full`.
- Use static checks and mocked Cargo locally. Zero Python and zero runtime dependencies. All new text is in English.
- Leave changes unstaged for cross-family review.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
- **Allowed local report**
  - `tmp/REPORT-bc2-probe-full.md`
- **Forbidden Paths**
  - All other paths, including the forbidden defaults in `harness.profile.json`, except the conditional path below.
- **Conditional Paths**
  - `.github/workflows/lazy.yml` under `BR460-EX1`.

## Feedback Loop

- **BR460-EX1** permits widening the opt-in probe so it checks the full bc2 library suite and verifies both alias coverage regressions ran and passed. The change is limited to `workflow_dispatch`-only CI tooling and ships `0/0/0` bytes (total gzip, total Brotli, cold gzip). Roll back by restoring `.github/workflows/lazy.yml` from `963ba66628`.

## Plan / Todo (lot-based)

- [x] **Lot 0 — Baseline and scope**
  - [x] Confirm the branch and base and declare `BR460-EX1`.
- [x] **Lot 1 — Full bc2 probe**
  - [x] Widen the Cargo invocation, apply the timeout, and assert the suite summary and both regression results.
- [x] **Lot 2 — Local verification**
  - [x] Extract and syntax-check the script, verify the mocked outcomes, and record the diff checks in the ignored report.
