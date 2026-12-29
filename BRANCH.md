# Build: Add opt-in split-loader CI

## Objective

Run the kernel's split-loader feature matrix on GitHub Actions for Lot 4a (#456) and subsequent Plan A lots. Keep pilot smoke as the default dispatch.

## Scope / Guardrails

- Branch `build/lazy-split-loader-ci`, based on `origin/main` at `53127f4688`, in worktree `tmp/lazy-split-loader-ci`.
- Use static local validation. The available 38 GB is below the 50 GB floor for local Cargo and Wasm builds.
- Zero Python, zero runtime dependencies, and all new text in English.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
- **Allowed local report**
  - `tmp/REPORT-lazy-split-loader-ci.md`
- **Forbidden Paths**
  - All other paths, including the forbidden defaults in `harness.profile.json`, except the conditional path under its declared exception.
- **Conditional Paths**
  - `.github/workflows/lazy.yml` under `BR457-EX1`.

## Feedback Loop

- **BR457-EX1** permits changes to `.github/workflows/lazy.yml`. GitHub Actions verifies the split-loader feature matrix because available local disk is below the 50 GB build floor. Impact is `0/0/0` shipped bytes and is limited to `workflow_dispatch` CI tooling. Roll back by removing the dispatch input, job conditions, and split-loader job to restore the pilot-only workflow.

## Plan / Todo

- [x] Confirm the worktree and base, and declare the workflow scope exception.
- [x] Add the opt-in feature matrix while preserving the pilot smoke steps.
- [x] Validate the workflow and scope locally and record the results in the ignored report.
