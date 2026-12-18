# Fix: Warm up the timed L8b printf tests

## Objective
Measure steady-state prospective printf limits independently of the first format call, retaining the 10 ms bound.

## Scope / Guardrails
- Keep the existing profiles and result assertions.
- Use the lane clone and bundle workflow. Keep build targets shared.
- Use no Python. Write commits and documentation in English.

## Branch Scope Boundaries
- **Allowed Paths**
  - `BRANCH.md`
  - `test/l8b-limits.test.mjs`
- **Forbidden Paths**
  - `kernel/**`, `host/**`, `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
- **Conditional Paths**
  - `DIVERGENCES.md` and `test/parity/exclusions.json` if an authorized parity change requires it.
- **Exception process**
  - Declare a scope exception with its reason, impact, and rollback before changing any conditional or forbidden path.

## Feedback Loop
- Report any suspected product defect to the owner for a decision.

## Plan / Todo
- **Lot 0 — Baseline**. Build and measure first and second printf calls, then run the existing limits tests under load.
- **Lot 1 — Timed warmup**. Exercise the formatter before the timing windows and repeat the tests under the same load.
- **Final validation**. Run the Node test suite, verify the bundle, and report results.
