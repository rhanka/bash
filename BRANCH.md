# Build: Compare four target-feature arms

## Objective

Implement Lot C1 of the browser lazy optimization plan. Compare the release baseline, tail calls, extended constants and both Wasm features using the pinned toolchain and a paired size, correctness, performance and compatibility gate.

## Scope / Guardrails

- Branch `build/size-trial-features` in `tmp/lazy-a0-std`, stacked on `c4a59d50c7`.
- Use ES modules and Node built-ins. Local verification uses Node syntax checks, offline `node:test` fixtures and Git diff and status checks.
- CI owns real toolchain builds, validation, browser checks, stack stress and paired benchmarks.
- English source and documentation. Zero Python, runtime dependencies, attribution trailers, commits or pushes in this worktree.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `tools/size-trials/features.mjs`
  - `tools/lazy/ci.mjs`
  - `test/lazy/features.test.mjs`
  - `tmp/REPORT-lazy-c1.md` (ignored local verification report)
- **Forbidden Paths (must not change in this branch)**
  - Every path outside the allowlist, including `dist/`, `tools/components.json`, `tools/build.mjs`, `tools/strip-panic-relocs.mjs`, `tools/size-trials/std.mjs`, `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**` and `LICENSE`.
  - `~/.codex`, `/tmp`, `tmp/refs/`, `tmp/bench-engines/` and `node_modules/`.
- **Conditional Paths (allowed only with explicit exception)**
  - None.
- **Exception process**
  - Record an approved exception ID `BRxx-EXn`, reason, impact and rollback in the Feedback Loop before editing a protected path.

## Feedback Loop

- No scope exceptions.

## Plan / Todo (lot-based)

- **Baseline and constraints.** Confirm the stack base, allowed paths and release flags.
- **Lot C1.** Plan isolated kernel and kernel-test builds, probe engine support, audit emitted opcodes and select the smallest qualifying feature subset.
- **Final validation.** Run the Node syntax checks and offline feature fixture mode, verify diff and scope, and record results for conductor review.
