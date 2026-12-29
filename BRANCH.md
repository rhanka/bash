# Build: Compare three standard library builds

## Objective

Implement Lot A0 of the browser lazy optimization plan. Compare plain, rebuild-only and immediate-abort builds with the pinned toolchain and a reproducible size and correctness gate.

## Scope / Guardrails

- Branch `build/size-trial-std` in `tmp/lazy-a0-std`, stacked on `0120d3e15e`.
- Use ES modules and Node built-ins. Local validation uses Node syntax checks, `node:test` fixtures and Git diff and status checks.
- Real Rust and Wasm builds, post-link validation and benchmarks belong to CI. No network or toolchain execution for the local lot.
- English source and documentation. No Python, runtime dependencies, attribution trailers, commits or pushes in this worktree.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `tools/size-trials/std.mjs`
  - `tools/lazy/ci.mjs`
  - `test/std-trial.test.mjs`
  - `tmp/REPORT-lazy-a0.md` (ignored local verification report)
- **Forbidden Paths (must not change in this branch)**
  - Every path outside the allowlist, including `dist/`, `tools/build.mjs`, `rust-toolchain.toml`, `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**` and `LICENSE`.
  - `~/.codex`, `/tmp`, `tmp/refs/`, `tmp/bench-engines/` and `node_modules/`.
- **Conditional Paths (allowed only with an explicit exception)**
  - None.
- **Exception process**
  - Record an approved exception ID `BRxx-EXn`, reason, impact and rollback in the Feedback Loop before editing any protected path.

## Feedback Loop

- No scope exceptions.

## Plan / Todo (lot-based)

- **Baseline and constraints.** Confirm the stack base, allowed paths and ordinary release flags.
- **Lot A0.** Specify the three isolated builds, verify compile and relocation evidence, measure artifacts and select a qualifying arm.
- **Final validation.** Run the Node syntax checks and offline fixture suite, check the diff and scope, and record the output for conductor review.
