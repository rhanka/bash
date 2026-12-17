# Feature — L16d S7 (R7) rg ignore rules

## Objective
Compile and stack directory-relative ignore patterns and command globs using L8a.
Give S3 resumable last-match decisions and per-directory cutoffs.

## Scope / Guardrails
- Work in `tmp/plan-r7` and commit in its local clone via `make commit` with hooks.
- English text, no attribution trailers, no Python or third-party dependencies.
- Keep shipped core growth at zero bytes and split before 950 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_ignore.rs`
  - `kernel/tests/l16d-s7.rs`
  - `test/l16d-s7.test.mjs`
  - `test/parity/l16d-s7.test.mjs`
  - `test/registry/l16d-s7.json`
  - `test/cases/l16d-s7/13-ignore-rules.{case,snap}.json` unchanged from origin/spec/remaining
- **Forbidden Paths (must not change in this branch)**
  - All other paths, including `Makefile`, `package.json`, `.github/workflows/**`,
    `.githooks/**`, `LICENSE`, `size-budget.json`, specs, exclusions and other slices.
- **Conditional Paths** None.
- **Exception process** Record BRxx-EXn with reason, impact and rollback before any exception.

## Feedback Loop
No exceptions requested. Review probes stay in the lane's ignored tmp/ directory.

## Plan / Todo (lot-based)
- [x] Lot 0 — Confirm B1 discovery and measure the PR merge base.
- [x] Lot L16d S7 — Compile filters, match, pop and test case 13 natively.
- [x] Review B1 — Retain invalid ranges in both stacks and test allowlist fallback and pop.
- [x] Final validation — Release tests, oracle hash, paired builds and R4 counts.
- [ ] Conductor — Remove branch scope before integration and replay with S5.
