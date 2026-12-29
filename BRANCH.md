# Build: Harden size trial arm identity for Lots A0 and C1

## Objective

Resolve the Muse R1 Medium M1 findings by enforcing each arm’s effective panic strategy and emitted WebAssembly features. Add the corresponding regressions and cover the A0 symlink guard and C1 locale and opcode audit behavior.

## Scope / Guardrails

- Branch `build/harden-a0-c1-m1` in `tmp/lazy-a0-c1-harden`, based on `99eddc11d6`.
- JavaScript and `node:test` only. Run one suite at a time with `--test-concurrency=2` after checking the 8,000 MB RAM threshold.
- No Cargo, rustc, rustup, wasm-opt, wasm-tools, browser, network, Python, or new runtime dependencies.
- No commits, pushes, or attribution trailers.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `tools/size-trials/std.mjs`
  - `test/std-trial.test.mjs`
  - `tools/size-trials/features.mjs`
  - `test/lazy/features.test.mjs`
- **Local report**
  - `tmp/REPORT-harden-a0-c1.md`
- **Forbidden Paths (must not change in this branch)**
  - All other paths, including `tools/lazy/ci.mjs`, `tools/build.mjs`, and `tools/components.json`
  - `dist/**`, `.github/workflows/**`, `package.json`, `Makefile`, `.githooks/**`, and `LICENSE`
- **Conditional Paths**
  - None.
- **Exception process**
  - Record any explicitly approved exception as `BRxx-EXn` in the Feedback Loop with its rationale, impact, and rollback.

## Feedback Loop

- The task requires no scope exceptions.

## Plan / Todo (lot-based)

- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm the worktree, branch, base, and path scope.
- [x] **Lot A0 — Panic strategy**
  - [x] Check the effective strategy per invocation and add regressions for arm mismatches and a real symlink escape.
- [x] **Lot C1 — Opcode evidence**
  - [x] Check for both required and unexpected opcodes and add contamination, environment, and SIMD regressions.
- [ ] **Final validation**
  - [ ] Run the four syntax checks, two sequential Node suites, and Git checks. Record the results in the local report.
