# Feature: L6b-3 S1 registry infrastructure

## Objective

Preserve independent registry expectations and discover private command parts for native builds.

## Scope / Guardrails

- Lot L6b-3 slice S1 (B1), in worktree `tmp/plan-b1`.
- Commit through `make commit` in the lane clone with the attribution hook active.
- Use no Python. Keep new text in English.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md` (branch-local)
  - `kernel/build.rs`
  - `kernel/src/cmd/mod.rs`
  - `kernel/tests/l6b3-s1.rs`
  - `test/l1b-exec.test.mjs`
  - `test/l2.test.mjs`
  - `test/l6b3-s1.test.mjs`
  - `test/parity/l6b3-s1.test.mjs`
  - `test/registry/index.mjs`
  - `test/registry/l6b3-s1.json`
  - `test/cases/l6b3-s1/**` (recorded oracle pair)
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `spec/lots/**`, and all paths owned by other slices
- **Conditional Paths**
  - Harness-profile conditional paths outside the allowlist require an explicit exception.
- **Exception process**
  - Declare a `BRxx-EXn` in the feedback loop with rationale, impact and rollback before editing.

## Feedback Loop

Scope exceptions and conductor decisions are recorded here.

## Plan / Todo (lot-based)

- [ ] Freeze independent registry expectations and preserve coverage assertions.
- [ ] Discover private command parts without adding shipped bytes.
- [ ] Replay `01-baseline` and run the native, JS and paired size gates.
