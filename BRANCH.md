# Fix: Independent calibration for PR 157 performance tests

## Objective
Detect subject-specific and shared kernel slowdowns with a fixed JavaScript calibration.
Require all clean samples before returning a measurement.

## Scope / Guardrails
- Work in `tmp/perf-relative` and commit in its temporary local clone.
- Limit changes to test code and this lot declaration.
- Use scoped Node tests and a release build with the shared Rust target.

## Branch Scope Boundaries
- **Allowed Paths**
  - `BRANCH.md`
  - `test/perf-relative.mjs`
  - `test/perf-relative.test.mjs`
  - `test/l4-perf.test.mjs`
  - `test/l5-perf.test.mjs`
- **Forbidden Paths**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - Production code and all other tracked paths
- **Conditional Paths**
  - None

## Feedback Loop
- Record validation and any open findings in `tmp/REPORT-fix-r2.md`.

## Plan / Todo
- [ ] Confirm the branch and measure baseline WASM size and R4.
- [ ] Replace kernel calibration, enforce clean-pair count, and add a regression test.
- [ ] Recalibrate the eight ceilings and verify both slowdown experiments.
- [ ] Run the release build and scoped tests, then verify and deliver the bundle.
