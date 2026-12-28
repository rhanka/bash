# Build: Verify the pinned wasm-split on demand

## Objective
On `build/verify-wasm-split` from `origin/main` at `06ca847161`, provide an independently verified Binaryen 132 splitter for offline use. Preserve the default optimizer installation and build output.

## Scope / Guardrails
- Apache-2.0. Use Node built-ins and the existing tar extraction path. No new dependencies.
- Make-only integration workflow in worktree `tmp/lazy-lot1-split-pin`. Use the Lot 1 light checks locally.
- Commits via `make commit` with attribution checks. No commits or pushes during this handoff.
- Zero Python. All new text in English. Tools changes require CODEOWNERS review.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `tools/lib.mjs`
  - `tools/fetch-tools.mjs`
  - `test/fetch-tools.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - Every other tracked path, including budgets, workflows, package manifests and shipped files.
  - `tools/pins.json`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `bench/**`
  - `.track/**`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `harness.profile.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - No exceptions authorized. Stop for scope review and record any proposed BRxx-EXn with reason, impact and rollback in the feedback loop.

## Feedback Loop
- No exceptions requested. Report any failed verification, missing member or CLI flag, cache or base preflight regression, unexpected change or distribution hash delta. Keep the current build on failure.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree, base and four permitted paths.
- [x] **Lot 1 — Verify the splitter on demand**
  - [x] Derive the sibling pin and validate the executable before use.
  - [x] Add opt-in fetching, local archive tests and a Linux x64 GitHub Actions smoke test.
  - [x] Run syntax checks and the local fetcher suite.
- [ ] **Final validation**
  - [ ] Run branch, lint, test and attribution gates at integration.
  - [ ] Require standard check and bench jobs, offline base preflight and real archive smoke. Compare distribution hashes on the same runner with unchanged caps.
  - [ ] Use this document as the PR body. Obtain CODEOWNERS review and owner sign-off before removing this file in the final pre-merge commit.
