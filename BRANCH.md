# Build: Tighten split-loader CI checks

## Objective

Verify the kernel's split-loader and bc2 incompatibility before the bc2 host checks. Compile the bc2 library and tests, then run the bc2 module tests.

## Scope / Guardrails

- Branch `build/lazy-split-loader-ci-fix`, based on `origin/main` at `2cd2a81696`, in worktree `tmp/fix-lazy-yml-bc2`.
- Use static validation and mocked Cargo locally. Run Cargo and Wasm builds only in CI.
- Zero Python, zero runtime dependencies, and all new text in English.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
- **Allowed local report**
  - `tmp/REPORT-fix-lazy-yml-bc2.md`
- **Forbidden Paths**
  - All other paths, including the forbidden defaults in `harness.profile.json`, except the conditional path under its declared exception.
- **Conditional Paths**
  - `.github/workflows/lazy.yml` under `BR458-EX1`.

## Feedback Loop

- **BR458-EX1** permits changes to `.github/workflows/lazy.yml` to avoid the pre-existing bc2 `alias_tests` hang in run `52474319949` and tighten the build-script guard check per Vibe review finding #2. Impact is `0/0/0` shipped bytes (total gzip, total Brotli, cold gzip) and is limited to `workflow_dispatch` CI tooling. Roll back by restoring `.github/workflows/lazy.yml` from `2cd2a81696`.
  The swarm requested the opt-in `bc2-probe` dispatch choice to check whether `coverage_fatal_unwind_matches_drained_schedules` finishes within 18 minutes on `main` and on Lot 4a. The probe ships `0/0/0` bytes.

## Plan / Todo (lot-based)

- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm the worktree and base and declare the workflow scope exception.
- [x] **Lot 1 — Split-loader workflow**
  - [x] Run and tighten the rejection check before the bc2 host checks.
  - [x] Compile the bc2 library and tests, then run the bc2 module tests in CI.
- [x] **Lot 2 — Local validation**
  - [x] Parse the YAML, syntax-check and mock the rejection step, and record the diff and status checks in the ignored report.
