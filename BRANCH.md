# Build: Measure A0 and C1 size trials in CI

## Objective

Collect real Rust 1.96.0 build logs and post-link size evidence for Lots A0 and C1 through a manually dispatched GitHub Actions workflow.

## Scope / Guardrails

- Branch `build/size-trials-ci` in `tmp/size-trials-ci`, based on `81c839bc58`.
- Use JavaScript ES modules, GitHub Actions YAML, and `node:test`. Run one local suite at a time with `--test-concurrency=2` when available RAM exceeds 8,000 MB.
- No local Cargo, rustc, rustup, wasm-opt, wasm-tools, browser, or network execution. Zero Python and runtime dependencies. All new text is in English.
- No commits, pushes, or AI attribution trailers.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `.github/workflows/size-trials.yml`
  - `tools/size-trials/ci-run.mjs`
  - `test/size-trials-ci.test.mjs`
- **Local report**
  - `tmp/REPORT-size-trials-ci-r2.md`
- **Forbidden Paths (must not change in this branch)**
  - All other paths, including existing workflows, `dist/**`, `package.json`, `Makefile`, `.githooks/**`, and `LICENSE`.
- **Conditional Paths**
  - `.github/workflows/size-trials.yml` requires the exception below.
- **Exception process**
  - Record the exception ID, reason, impact, and rollback under Feedback Loop.

## Feedback Loop

- **BR453-EX1** permits adding `.github/workflows/size-trials.yml` to collect trial evidence on GitHub-hosted runners. The workflow runs on manual dispatch with read-only repository permissions and uploads trial artifacts with a 14-day retention period. Roll back by removing the workflow file.

## CI measurement

- A0 installs `rust-src` for Rust `1.96.0` and locates it with `rustc +1.96.0 --print sysroot`. The preparation step requires the sysroot library's `Cargo.lock` and primes Cargo's registry cache from the corresponding `Cargo.toml` with `cargo +1.96.0 fetch --locked --target wasm32-wasip2`. Every A0 and C1 build uses `--locked --offline`.
- A0 records the raw size evaluation and reports `stop` pending runtime trap, poison, stack, and limit regression evidence. Measurement failures fail the step after it writes the reports and job summary.
- C1 checks Node WebAssembly feature support before measurement and has a 45-minute job timeout. Both trials upload JSON, Markdown, and verbose Cargo logs. Scratch work lives directly under `tmp/` and each Cargo target is removed after its build and post-link attempt.

## Plan / Todo (lot-based)

- [x] **Lot 0 — Baseline and constraints**
  - Confirm the worktree, branch, and base. Declare the workflow scope exception.
- [x] **Lot 1 — CI measurement**
  - Add the manual workflow, trial driver, and stubbed regression tests.
- [x] **Final validation**
  - Run syntax checks, the focused Node suite, the branch scope check, and Git checks. Record results in the local report.
